#![cfg(unix)]
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use zunder_testing::*;

fn program(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[test]
fn rejects_a_bad_baseline_before_touching_the_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let old = program(dir.path(), "old", "printf 'sensitive'; exit 2");
    let case = Case::new(
        "sample",
        "invalid",
        Observation {
            status: 2,
            ..Default::default()
        },
    );
    let err = case.compare(&old, Path::new("/missing")).unwrap_err();
    assert_eq!(format!("{err:?}"), "sample invalid reference: [Stdout]");
}

#[test]
fn rejects_no_op_file_changes_before_starting_the_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let noop = program(dir.path(), "noop", "exit 0");
    let file = FileState {
        content: b"original".to_vec(),
        mode: 0o600,
    };
    for state in [None, Some(file.clone())] {
        let mut expected = Observation::default();
        expected.changes.insert("item".into(), state.clone());
        let mut case = Case::new("demo", "unchanged", expected);
        if let Some(initial) = state {
            case.files.insert("item".into(), initial);
        }
        for candidate in [&noop, &dir.path().join("missing")] {
            assert_eq!(
                case.compare(&noop, candidate).unwrap_err().fault,
                Fault::Input
            );
        }
    }

    let delete = program(dir.path(), "delete", "rm item");
    let mut expected = Observation::default();
    expected.changes.insert("item".into(), None);
    let mut case = Case::new("demo", "delete", expected);
    case.files.insert("item".into(), file);
    case.compare(&delete, &delete).unwrap();
}

#[test]
fn detects_each_delta_and_resets_the_case_at_identical_paths() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("paths");
    let script = r#"set -eu
test ! -f "$HOME/.cache/seen"
mkdir -p "$HOME/.cache"
touch "$HOME/.cache/seen"
printf '%s\n' "$PWD:$HOME:$TMPDIR" >> "$MARKER"
test "$1" = 'one word'
test "$EXPLICIT" = yes
cat
printf 'err\n' >&2
exit 3"#;
    let old = program(dir.path(), "old", script);
    let mut case = Case::new(
        "demo",
        "run",
        Observation {
            status: 3,
            stdout: b"\xffx\n".to_vec(),
            stderr: b"err\n".to_vec(),
            ..Default::default()
        },
    );
    case.args.push("one word".into());
    case.env
        .insert("MARKER".into(), marker.to_str().unwrap().into());
    case.stdin = b"\xffx\n".to_vec();
    case.env.insert("EXPLICIT".into(), "yes".into());
    case.files.insert(
        "private".into(),
        FileState {
            content: b"old".to_vec(),
            mode: 0o640,
        },
    );
    case.compare(&old, &old).unwrap();
    let paths = fs::read_to_string(marker).unwrap();
    let lines = paths.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], lines[1]);
    assert!(!Path::new(lines[0].split(':').next().unwrap()).exists());
    for (edit, field) in [
        ("printf x", Field::Stdout),
        ("printf x >&2", Field::Stderr),
        ("exit 4", Field::Status),
        ("printf new > private", Field::Content),
        ("chmod 600 private", Field::Mode),
        ("rm private", Field::Deleted),
        ("touch sensitive", Field::Created),
    ] {
        let new = program(
            dir.path(),
            "new",
            &script.replace("exit 3", &format!("{edit}\nexit 3")),
        );
        let err = case.compare(&old, &new).unwrap_err();
        assert_eq!(err.fault, Fault::Drift(vec![field]));
        assert!(!format!("{err:?}").contains("sensitive"));
    }
}

#[test]
fn rejects_shared_cache_overrides_without_touching_caller_data() {
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let owned = cache.path().join("owned");
    fs::write(&owned, "keep").unwrap();
    let cold = program(
        dir.path(),
        "cold",
        r#"cache=${XDG_CACHE_HOME:-$HOME/.cache}
mkdir -p "$cache" && test ! -f "$cache/seen" && touch "$cache/seen""#,
    );
    let warm = program(
        dir.path(),
        "warm",
        r#"test -f "${XDG_CACHE_HOME:-$HOME/.cache}/seen""#,
    );
    let mut case = Case::new("demo", "cache", Observation::default());
    case.compare(&cold, &cold).unwrap();
    assert_eq!(
        case.compare(&cold, &warm).unwrap_err().fault,
        Fault::Drift(vec![Field::Status])
    );

    case.env.insert(
        "XDG_CACHE_HOME".into(),
        cache.path().to_str().unwrap().into(),
    );
    assert_eq!(case.compare(&cold, &warm).unwrap_err().fault, Fault::Input);
    assert!(!cache.path().join("seen").exists());
    assert_eq!(fs::read_to_string(owned).unwrap(), "keep");
}

#[test]
fn only_the_exact_transition_is_allowed_and_explicit_legacy_stays_exact() {
    let dir = tempfile::tempdir().unwrap();
    let old = program(dir.path(), "old", "printf 'old\\n'");
    let candidate = program(
        dir.path(),
        "new",
        r#"if [ "$*" = '--json --output-schema legacy' ]; then printf 'old\n'; else printf 'new\n'; fi"#,
    );
    let mut case = Case::new(
        "demo",
        "show",
        Observation {
            stdout: b"old\n".to_vec(),
            ..Default::default()
        },
    );
    case.args.push("--json".into());
    let change = StdoutChange {
        tool: "demo",
        case: "show",
        stage: "switch",
        before: b"old\n",
        after: b"new\n",
    };
    let check = |binary: &Path, stage| case.transition(&old, binary, stage, &change);
    assert_eq!(
        case.compare(&old, &candidate).unwrap_err().fault,
        Fault::Drift(vec![Field::Stdout])
    );
    check(&candidate, "switch").unwrap();
    case.legacy(&old, &candidate).unwrap();
    for other in [
        StdoutChange {
            case: "other",
            ..change
        },
        StdoutChange {
            tool: "other",
            ..change
        },
        StdoutChange {
            before: b"wrong",
            ..change
        },
    ] {
        assert_eq!(
            case.transition(&old, &candidate, "switch", &other)
                .unwrap_err()
                .fault,
            Fault::Input
        );
    }
    assert!(check(&candidate, "announce").is_err());
    assert!(check(&old, "switch").is_err());
    assert!(check(&program(dir.path(), "alter", "printf new"), "switch").is_err());
    let extra = program(
        dir.path(),
        "extra",
        "printf 'new\\n'; printf x >&2; touch extra; exit 1",
    );
    assert_eq!(
        check(&extra, "switch").unwrap_err().fault,
        Fault::Drift(vec![
            Field::Stdout,
            Field::Stderr,
            Field::Status,
            Field::Created
        ])
    );
}

#[test]
fn incomplete_runs_fail_and_the_next_case_is_clean() {
    let dir = tempfile::tempdir().unwrap();
    let old = program(dir.path(), "old", "exit 0");
    let mut case = Case::new("demo", "run", Observation::default());
    case.timeout = std::time::Duration::from_secs(1);
    let marker = dir.path().join("path");
    case.env
        .insert("MARKER".into(), marker.to_str().unwrap().into());
    for (script, expected) in [
        ("touch abandoned; kill -KILL $$", Fault::Interrupted),
        ("touch abandoned; sleep 20", Fault::Timeout),
        ("head -c 1048577 /dev/zero", Fault::Capture),
        ("ln -s /dev/null unexpected", Fault::Capture),
    ] {
        let new = program(dir.path(), "new", &format!("pwd > \"$MARKER\"\n{script}"));
        assert_eq!(case.compare(&old, &new).unwrap_err().fault, expected);
        let root = fs::read_to_string(&marker).unwrap();
        assert!(!Path::new(root.trim_end()).exists());
        case.compare(&old, &old).unwrap();
    }
    assert_eq!(
        case.compare(&old, &dir.path().join("missing"))
            .unwrap_err()
            .fault,
        Fault::Spawn
    );
}

#[test]
fn shims_record_literal_arguments_in_private_concurrent_cases() {
    std::thread::scope(|scope| {
        for value in ["first", "second"] {
            scope.spawn(move || {
                let dir = tempfile::tempdir().unwrap();
                let invocation = "touch 'real ran' '' 'two words'";
                let cli = program(dir.path(), "demo", invocation);
                let mut case = Case::new(
                    "demo",
                    "shim",
                    Observation {
                        status: 9,
                        stdout: value.as_bytes().into(),
                        stderr: b"test".into(),
                        ..Default::default()
                    },
                );
                case.shims.insert(
                    "touch".into(),
                    Shim {
                        stdout: value.as_bytes().into(),
                        stderr: b"test".into(),
                        status: 9,
                        calls: vec![vec!["real ran".into(), "".into(), "two words".into()]],
                    },
                );
                case.compare(&cli, &cli).unwrap();
                let twice = format!("{invocation} >/dev/null 2>&1; {invocation}");
                for script in ["touch other", &twice] {
                    let bad = program(dir.path(), "bad", script);
                    assert_eq!(
                        case.compare(&cli, &bad).unwrap_err().fault,
                        Fault::Drift(vec![Field::Calls])
                    );
                }
            });
        }
    });
}

#[test]
fn freshly_written_programs_can_run_while_other_cases_spawn() {
    std::thread::scope(|scope| {
        for _ in 0..12 {
            scope.spawn(|| {
                let dir = tempfile::tempdir().unwrap();
                for i in 0..20 {
                    let path = program(dir.path(), &i.to_string(), "exit 0");
                    Case::new("demo", "run", Observation::default())
                        .compare(&path, &path)
                        .unwrap();
                }
            });
        }
    });
}
