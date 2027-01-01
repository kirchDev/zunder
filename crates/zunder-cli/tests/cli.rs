#![cfg(unix)]
use serde_json::json;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
use zunder_testing::Mcp;

fn run(path: &Path, args: &[&str], code: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_zunder"))
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(code), "{args:?} {text}");
    text
}

#[test]
fn offline_project() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("example");
    assert!(run(&path, &["new"], 0).contains("incomplete"));
    assert!(!path.join("install.sh").exists());
    assert!(
        !fs::read_to_string(path.join("Cargo.toml"))
            .unwrap()
            .contains("binstall")
    );
    assert!(
        Command::new(env!("CARGO"))
            .current_dir(&path)
            .env("CARGO_TARGET_DIR", tmp.path().join("target"))
            .args(["build", "--offline"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(path.join("README.md"), "Try `example inspect 'two words'`.").unwrap();
    let built = snapshot(&path);
    for _ in 0..2 {
        let output = Command::new(env!("CARGO"))
            .current_dir(&path)
            .env("CARGO_TARGET_DIR", tmp.path().join("target"))
            .args(["test", "--offline", "--locked", "check_reference"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("test check_reference ... ok"));
        assert_eq!(snapshot(&path), built);
    }
    let run_task = || {
        Command::new(env!("CARGO"))
            .current_dir(&path)
            .env("CARGO_TARGET_DIR", tmp.path().join("target"))
            .args(["run", "--offline", "--locked", "--example", "reference"])
            .status()
            .unwrap()
    };
    assert!(run_task().success());
    assert_eq!(snapshot(&path), built);
    let command = path.join("src/commands.rs");
    edit(&command, "Inspect a value.", "Describe an input.");
    let stale = Command::new(env!("CARGO"))
        .current_dir(&path)
        .env("CARGO_TARGET_DIR", tmp.path().join("target"))
        .args(["test", "--offline", "--locked", "check_reference"])
        .output()
        .unwrap();
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stdout).contains("stale docs/reference.md"));
    assert!(run_task().success());
    assert!(
        fs::read_to_string(path.join("docs/reference.md"))
            .unwrap()
            .contains("Describe an input")
    );
    run(&path, &["status"], 0);
    Mcp {
        tools: json!([{"name":"inspect","description":"Inspect a value",
            "inputSchema":{"type":"object","properties":{"value":{"type":"string","minLength":1}},"required":["value"],"additionalProperties":false},
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}}]),
        read:"inspect",
        arguments:json!({"value":"read"}),
        expected:json!({"command":"inspect","data":{"value":"read"},"ok":true,"schemaVersion":1}),
    }.check(&tmp.path().join("target/debug/example"),&["mcp"]).unwrap();
}

fn key() -> String {
    minisign::KeyPair::generate_unencrypted_keypair(minisign::KeyAlgorithm::Ed25519)
        .unwrap()
        .pk
        .to_base64()
}

fn edit(file: impl AsRef<Path>, from: &str, to: &str) {
    let old = fs::read_to_string(&file).unwrap();
    assert!(old.contains(from));
    fs::write(file, old.replace(from, to)).unwrap();
}

#[test]
fn signing_rotation() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    let first = key();
    let second = key();
    run(&path, &["new", "--public-key", &first], 0);
    for expected in [&first, &second] {
        if expected == &second {
            edit(
                path.join("Cargo.toml"),
                &format!("public-key = \"{first}\""),
                &format!("public-key = \"{second}\""),
            );
            run(&path, &["sync"], 0);
        }
        for file in ["Cargo.toml", "install.sh", "release.pub", "src/release.rs"] {
            let bytes = fs::read_to_string(path.join(file)).unwrap();
            assert_eq!(
                bytes.matches(expected).count(),
                if file == "Cargo.toml" { 2 } else { 1 },
                "{file}"
            );
            if expected == &second {
                assert!(!bytes.contains(&first));
            }
        }
        let state = fs::read_to_string(path.join(".zunder/state.json")).unwrap();
        assert!(!state.contains(expected));
        assert!(!state.contains(tmp.path().to_str().unwrap()));
        assert!(run(&path, &["sync"], 0).contains("current"));
        assert_eq!(
            state,
            fs::read_to_string(path.join(".zunder/state.json")).unwrap()
        );
    }
    assert!(
        Command::new(env!("CARGO"))
            .current_dir(&path)
            .env("CARGO_TARGET_DIR", tmp.path().join("target"))
            .args(["test", "--offline"])
            .status()
            .unwrap()
            .success()
    );
}

fn snapshot(root: &Path) -> Vec<(std::path::PathBuf, Vec<u8>, u32)> {
    use std::os::unix::fs::PermissionsExt;
    let mut files = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
        } else {
            files.push((
                path.clone(),
                fs::read(&path).unwrap(),
                fs::metadata(path).unwrap().permissions().mode(),
            ));
        }
    }
    files.sort();
    files
}

#[test]
fn sync_groups_zunder_updates_without_overwriting_local_jobs() {
    use sha2::{Digest, Sha256};

    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let policy = path.join(".github/dependabot.yml");
    let generated = fs::read_to_string(&policy).unwrap();
    let header = "version: 2\nupdates:\n";
    let section = generated.strip_prefix(header).unwrap();
    let template = include_str!("../templates/dependabot.yml.in");
    assert_eq!(
        section,
        format!("# zunder:begin cargo\n{template}# zunder:end cargo\n")
    );

    // Simulate a managed section from before grouping, between local jobs.
    let old = section.replace("      zunder:\n        patterns: ['zunder*']\n", "");
    assert_ne!(old, section);
    let npm = "  - package-ecosystem: npm\n    directory: /\n    schedule: {interval: daily}\n";
    let actions = "  - package-ecosystem: github-actions\n    directory: /\n    schedule: {interval: monthly}\n";
    fs::write(&policy, format!("{header}{npm}{old}{actions}")).unwrap();
    let state = path.join(".zunder/state.json");
    let mut baseline: serde_json::Value =
        serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    let digest: String = Sha256::digest(old.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    baseline["checksums"][".github/dependabot.yml#cargo"] = json!(digest);
    fs::write(&state, baseline.to_string()).unwrap();

    assert!(run(&path, &["sync"], 0).contains("change .github/dependabot.yml#cargo"));
    assert_eq!(
        fs::read_to_string(&policy).unwrap(),
        format!("{header}{npm}{section}{actions}")
    );
    let synced = snapshot(&path);
    assert!(run(&path, &["sync"], 0).contains("current"));
    assert_eq!(snapshot(&path), synced);

    edit(&policy, "zunder*", "zunder-term");
    let edited = snapshot(&path);
    for command in ["status", "sync"] {
        assert!(run(&path, &[command], 1).contains("conflict .github/dependabot.yml#cargo"));
        assert_eq!(snapshot(&path), edited);
    }
}

#[test]
fn sync_manages_cargo_deny_policy() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let policy = path.join("deny.toml");
    let canonical = include_bytes!("../../../deny.toml").as_slice();
    assert_eq!(fs::read(&policy).unwrap(), canonical);

    // A project synced before the policy existed has no checksum for it.
    let state = path.join(".zunder/state.json");
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    let checksums = old["checksums"].as_object_mut().unwrap();
    assert!(checksums.remove("deny.toml").is_some());
    fs::write(&state, old.to_string()).unwrap();
    fs::remove_file(&policy).unwrap();
    assert!(run(&path, &["sync"], 0).contains("change deny.toml"));
    assert_eq!(fs::read(&policy).unwrap(), canonical);
    let synced = snapshot(&path);
    run(&path, &["sync"], 0);
    assert_eq!(snapshot(&path), synced);

    fs::write(&policy, "# local policy\n").unwrap();
    let edited = snapshot(&path);
    for command in ["status", "sync"] {
        assert!(run(&path, &[command], 1).contains("conflict deny.toml"));
        assert_eq!(snapshot(&path), edited);
    }
    fs::write(&policy, canonical).unwrap();
    run(&path, &["sync"], 0);
    run(&path, &["status"], 0);
    assert_eq!(snapshot(&path), synced);
}

#[test]
fn whole_plan() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    let cargo = path.join("Cargo.toml");
    let workflow = path.join(".github/workflows/release.yml");
    let original = fs::read_to_string(&workflow).unwrap();
    let (tag, sha) = include_str!("../../../scripts/bumpthis.pin")
        .trim()
        .split_once(' ')
        .unwrap();
    assert!(original.contains(&format!("@{sha} # {tag}")));
    assert!(original.contains(&format!("cli-tag: {tag}")));
    let local = "  local:\n    runs-on: ubuntu-latest\n    steps: [{ run: echo local }]\n";
    fs::write(&workflow, format!("{original}{local}")).unwrap();
    let original =
        fs::read_to_string(&cargo).unwrap() + "\n[features]\n# keep this spacing\nlocal  = []\n";
    fs::write(&cargo, &original).unwrap();
    edit(&cargo, "tag-prefix = \"v\"", "tag-prefix = \"demo-v\"");
    let clean = fs::read_to_string(&cargo).unwrap();
    edit(&cargo, "pkg-fmt = \"tgz\"", "pkg-fmt = \"zip\"");
    let public = fs::read(path.join("release.pub")).unwrap();
    fs::remove_file(path.join("release.pub")).unwrap();
    let snapshot_before = snapshot(&path);
    let report = run(&path, &["sync"], 1);
    for expected in [
        "conflict Cargo.toml#binstall",
        "conflict release.pub",
        "change install.sh",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    assert_eq!(snapshot_before, snapshot(&path));
    fs::write(&cargo, clean).unwrap();
    fs::write(path.join("release.pub"), public).unwrap();
    run(&path, &["sync"], 0);
    assert!(
        fs::read_to_string(&cargo)
            .unwrap()
            .ends_with("local  = []\n")
    );
    assert!(fs::read_to_string(workflow).unwrap().ends_with(local));
    assert!(
        fs::read_to_string(path.join("install.sh"))
            .unwrap()
            .contains("demo-v")
    );
    let synced = snapshot(&path);
    run(&path, &["sync"], 0);
    assert_eq!(synced, snapshot(&path));
}

#[test]
fn status_agrees_with_policy_checker() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let check = |code, problem: &str| {
        let before = snapshot(&path);
        let reference = Command::new("node")
            .arg("scripts/check-policy-parity.ts")
            .current_dir(&path)
            .output()
            .unwrap();
        assert_eq!(reference.status.code(), Some(code));
        let report = run(&path, &["status"], code);
        assert!(
            report.contains("current") && report.contains(problem),
            "{report}"
        );
        assert_eq!(before, snapshot(&path));
    };
    check(0, "Deliberate structural differences");
    let rules = path.join(".codex/rules/default.rules");
    let original = fs::read_to_string(&rules).unwrap();
    fs::write(
        &rules,
        format!("{original}\nprefix_rule(pattern=[\"extra\"], decision=\"forbidden\")\n"),
    )
    .unwrap();
    check(1, "Forbidden by Codex");
    fs::write(&rules,format!("{original}\nprefix_rule(pattern=[\"aws\",\"iam\",\"delete-\"], decision=\"forbidden\")\n")).unwrap();
    check(1, "no longer a structural difference");
    fs::write(&rules, original).unwrap();
    let claude = path.join(".claude/settings.json");
    edit(&claude, "\"deny\": [", "\"deny\": [\"Bash(extra:*)\",");
    check(1, "Denied by Claude");
    edit(&claude, "\"Bash(extra:*)\",", "");
    edit(
        path.join("Cargo.toml"),
        "env = \"DEMO\"",
        "env = \"EXAMPLE\"",
    );
    let before = snapshot(&path);
    let report = run(&path, &["status"], 1);
    assert!(
        report.contains("change src/release.rs") && report.contains("Policy parity check passed")
    );
    assert_eq!(before, snapshot(&path));
}

#[test]
fn busy_for_every_competitor() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let lock = fs::File::open(&path).unwrap();
    lock.try_lock().unwrap();
    let before = snapshot(&path);
    for command in ["new", "sync", "status"] {
        assert!(run(&path, &[command], 2).contains("busy"));
    }
    assert_eq!(before, snapshot(&path));
    // A concurrent fork can retain a copy until it execs.
    let _inherited = lock.try_clone().unwrap();
    lock.unlock().unwrap();
    run(&path, &["status"], 0);
    run(&path, &["new"], 2);
    assert_eq!(before, snapshot(&path));
}

#[test]
fn generated_project_ships_both_platforms() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let platform = path.join(".zunder/framework/zunder-platform/src");
    for module in [
        "access.rs",
        "access/unix.rs",
        "access/windows.rs",
        "replace.rs",
    ] {
        assert!(platform.join(module).is_file(), "missing {module}");
    }
}

fn check_generator_release(generator: &str) {
    // A promotion still carries the previous release notes. A managed PR must
    // replace the development version, even if a version selector was lost.
    if !env!("CARGO_PKG_VERSION_PRE").is_empty()
        && std::env::var("GITHUB_HEAD_REF").as_deref() != Ok("bumpthis/release/main")
    {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(package["version"], generator, "generator release drift");
    if env!("CARGO_PKG_VERSION_MAJOR") == "0" && env!("CARGO_PKG_VERSION_PATCH") == "0" {
        let notes = fs::read_to_string(root.join("CHANGELOG.md")).unwrap();
        let mut lines = notes.lines();
        assert!(
            lines
                .next()
                .unwrap()
                .starts_with(&format!("# {generator} "))
        );
        assert!(
            lines
                .take_while(|line| !line.starts_with("# "))
                .any(|line| {
                    line.split_once("**Migration**")
                        .is_some_and(|(_, text)| text.contains(char::is_alphanumeric))
                }),
            "include migration steps or state that none are needed in this minor's change file"
        );
    }
}

#[test]
fn portable_baseline() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let state = path.join(".zunder/state.json");
    let bytes = fs::read_to_string(&state).unwrap();
    let meta: serde_json::Value = serde_json::from_str(&bytes).unwrap();
    assert_eq!(meta["revision"], "3876c9b3e2085a11be6124daafcc8fefd15d263e");
    assert_eq!(
        meta["scaffold"],
        "ed2ed87124612445d7dc26a678dd808a3a6f5282d6f8b1e2ec224a55a0b280d0"
    );
    assert_eq!(meta["generator"], env!("CARGO_PKG_VERSION"));
    check_generator_release(meta["generator"].as_str().unwrap());
    let clone = tmp.path().join("elsewhere");
    for (name, data, mode) in snapshot(&path) {
        use std::os::unix::fs::PermissionsExt;
        let copy = clone.join(name.strip_prefix(&path).unwrap());
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::write(&copy, data).unwrap();
        fs::set_permissions(copy, fs::Permissions::from_mode(mode)).unwrap();
    }
    fs::write(
        clone.join(".tituskirch-skills.records.json"),
        "local history",
    )
    .unwrap();
    let before = snapshot(&clone);
    run(&clone, &["status"], 0);
    run(&clone, &["sync"], 0);
    assert_eq!(snapshot(&clone), before);
    fs::remove_file(&state).unwrap();
    run(&path, &["sync"], 0);
    assert_eq!(fs::read_to_string(&state).unwrap(), bytes);
    edit(
        path.join("Cargo.toml"),
        "env = \"DEMO\"",
        "env = \"SECOND\"",
    );
    fs::remove_file(&state).unwrap();
    for unknown in [
        None,
        Some(bytes.replace("\"schema\": 1", "\"schema\": 999")),
        Some("broken".into()),
    ] {
        if let Some(value) = unknown {
            fs::write(&state, value).unwrap();
        }
        let before = snapshot(&path);
        assert!(run(&path, &["sync"], 1).contains("conflict src/release.rs"));
        assert_eq!(snapshot(&path), before);
    }
}

#[test]
fn validate_before_publication() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    assert_eq!(
        Command::new(env!("CARGO_BIN_EXE_zunder"))
            .arg("new")
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    run(&path, &["new", "--public-key", "invalid"], 2);
    assert!(!path.exists());
    let invalid = tmp.path().join("bad name");
    run(&invalid, &["new"], 2);
    assert!(!invalid.exists());
    run(&path, &["new"], 0);
    let cargo = path.join("Cargo.toml");
    let original = fs::read_to_string(&cargo).unwrap();
    for (from, to) in [
        ("bin = \"demo\"", "bin = \"different\""),
        ("env = \"DEMO\"", "env = \"NOT A NAME\""),
        ("npm = \"demo\"", "npm = \"../demo\""),
        ("env = \"DEMO\"", "public-key = \"bogus\""),
        ("env = \"DEMO\"", "env = \"DEMO\"\npublic-key = \"bogus\""),
    ] {
        fs::write(&cargo, original.replace(from, to)).unwrap();
        let before = snapshot(&path);
        run(&path, &["sync"], 2);
        assert_eq!(before, snapshot(&path));
    }
}

fn release_gate(path: &Path) -> bool {
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(path.join("package.json")).unwrap()).unwrap();
    Command::new("sh")
        .current_dir(path)
        .env(
            "PATH",
            format!(
                "{}:{}",
                Path::new(env!("CARGO_BIN_EXE_zunder"))
                    .parent()
                    .unwrap()
                    .display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .args(["-c", package["scripts"]["check:release"].as_str().unwrap()])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn incomplete_signing_disables_release_gate() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    let public = key();
    run(&path, &["new", "--public-key", &public], 0);
    assert!(release_gate(&path));
    edit(
        path.join("Cargo.toml"),
        &format!("public-key = \"{public}\""),
        "",
    );
    assert!(!release_gate(&path));
    run(&path, &["sync"], 0);
    assert!(!release_gate(&path));
    assert!(!path.join("install.sh").exists());
    assert!(!path.join("release.pub").exists());
    assert!(
        fs::read_to_string(path.join("src/release.rs"))
            .unwrap()
            .contains("= None;")
    );
    assert!(
        !fs::read_to_string(path.join("Cargo.toml"))
            .unwrap()
            .contains("binstall")
    );
    assert!(run(&path, &["status"], 0).contains("signing incomplete"));
}

#[test]
fn damaged_provenance_never_authorizes_an_update() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    edit(
        path.join("Cargo.toml"),
        "env = \"DEMO\"",
        "env = \"CHANGED\"",
    );
    let file = path.join(".zunder/state.json");
    let original = fs::read(&file).unwrap();
    for field in ["revision", "scaffold", "generator"] {
        let mut state: serde_json::Value = serde_json::from_slice(&original).unwrap();
        state[field] = json!("unknown");
        fs::write(&file, state.to_string()).unwrap();
        let before = snapshot(&path);
        let report = run(&path, &["sync"], 1);
        assert!(
            report.contains("conflict .zunder/state.json")
                && report.contains("conflict src/release.rs")
        );
        assert_eq!(before, snapshot(&path));
    }
}

#[test]
fn broken_generated_toml_reports_all_conflicts() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    edit(path.join("Cargo.toml"), "pkg-fmt = \"tgz\"", "pkg-fmt = ");
    fs::write(path.join("install.sh"), "edited").unwrap();
    let before = snapshot(&path);
    for command in ["sync", "status"] {
        let report = run(&path, &[command], 1);
        assert!(
            report.contains("conflict install.sh")
                && report.contains("conflict Cargo.toml#binstall"),
            "{report}"
        );
        assert_eq!(before, snapshot(&path));
    }
}

#[test]
fn product_matches_the_cargo_binary() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    let cargo = path.join("Cargo.toml");
    let original = fs::read_to_string(&cargo).unwrap();
    let explicit = |bin| format!("{original}\n[[bin]]\nname = \"{bin}\"\npath = \"src/main.rs\"\n");
    fs::write(&cargo, explicit("renamed")).unwrap();
    let before = snapshot(&path);
    assert!(run(&path, &["status"], 2).contains("binary"));
    assert!(!release_gate(&path));
    assert_eq!(before, snapshot(&path));
    edit(&cargo, "tag-prefix = \"v\"", "tag-prefix = \"demo-v\"");
    let before = snapshot(&path);
    assert!(run(&path, &["sync"], 2).contains("binary"));
    assert_eq!(before, snapshot(&path));
    fs::write(
        &cargo,
        explicit("demo").replacen("name = \"demo\"", "name = \"other\"", 1),
    )
    .unwrap();
    assert!(release_gate(&path));
    run(&path, &["status"], 0);
    run(&path, &["sync"], 0);
    fs::remove_file(path.join("src/main.rs")).unwrap();
    assert!(!release_gate(&path));
}

#[test]
fn duplicate_binstall_blocks_even_a_noop_release() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    let cargo = path.join("Cargo.toml");
    let original = fs::read_to_string(&cargo).unwrap();
    fs::write(
        &cargo,
        format!("{original}\n[package.metadata.binstall]\ncustom = true\n"),
    )
    .unwrap();
    let before = snapshot(&path);
    for command in ["sync", "status"] {
        let report = run(&path, &[command], 1);
        assert!(report.contains("conflict Cargo.toml#binstall"), "{report}");
    }
    assert!(!release_gate(&path));
    assert_eq!(before, snapshot(&path));
    fs::write(
        cargo,
        format!("{original}\n[package.metadata.local]\ncustom = true\n"),
    )
    .unwrap();
    assert!(release_gate(&path));
}

#[test]
fn undecodable_outputs_do_not_hide_other_conflicts() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    let installer = path.join("install.sh");
    let public = path.join("release.pub");
    let ci = path.join(".github/workflows/ci.yml");
    let original = [&installer, &public, &ci].map(|p| fs::read(p).unwrap());
    fs::write(&installer, [0xff, 0xfe, b'#', 0]).unwrap();
    fs::remove_file(&public).unwrap();
    edit(&ci, "name: CI", "name: Local");
    let before = snapshot(&path);
    for command in ["sync", "status"] {
        let report = run(&path, &[command], 1);
        for id in ["install.sh", "release.pub", ".github/workflows/ci.yml#jobs"] {
            assert!(report.contains(&format!("conflict {id}")), "{report}");
        }
        assert_eq!(before, snapshot(&path));
    }
    let cargo = path.join("Cargo.toml");
    let clean = fs::read(&cargo).unwrap();
    let mut damaged = clean.clone();
    let pos = fs::read_to_string(&cargo).unwrap().find("pkg-fmt").unwrap();
    damaged[pos] = 0xff;
    fs::write(&cargo, damaged).unwrap();
    fs::write(&ci, [0xff]).unwrap();
    let before = snapshot(&path);
    let report = run(&path, &["sync"], 1);
    for id in [
        "Cargo.toml#binstall",
        "install.sh",
        "release.pub",
        ".github/workflows/ci.yml#jobs",
    ] {
        assert!(report.contains(&format!("conflict {id}")), "{report}");
    }
    assert_eq!(before, snapshot(&path));
    fs::write(cargo, clean).unwrap();
    for (file, bytes) in [installer, public, ci].into_iter().zip(original) {
        fs::write(file, bytes).unwrap();
    }
    run(&path, &["sync"], 0);
    assert!(release_gate(&path));
}

#[test]
fn command_status_survives_closed_pipes() {
    fn closed_pipe() -> std::process::Stdio {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        writer.into()
    }

    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let check = |command: &str, code| {
        let status = Command::new(env!("CARGO_BIN_EXE_zunder"))
            .arg(command)
            .arg(&path)
            .stdout(closed_pipe())
            .stderr(closed_pipe())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(code), "{command}");
    };
    check("status", 0);
    check("new", 2);
    edit(path.join("Cargo.toml"), "env = \"DEMO\"", "env = \"NEXT\"");
    check("status", 1);
    check("sync", 0);
    run(&path, &["status"], 0);

    for command in ["status", "--help"] {
        // An unconnected datagram socket rejects writes without a broken pipe.
        let socket = std::os::unix::net::UnixDatagram::unbound().unwrap();
        let fd: std::os::fd::OwnedFd = socket.into();
        let status = Command::new(env!("CARGO_BIN_EXE_zunder"))
            .current_dir(&path)
            .arg(command)
            .stdout(fd)
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(2), "{command}");
    }
}

fn palette() -> serde_json::Value {
    json!({
        "colors":{"accent":{"dark":"#38bdf8"}},
        "terminal":{
            "accent":{"ref":"colors.accent.dark","ansi256":75},
            "info":{"rgb":"#010203","ansi256":0},
            "success":{"rgb":"#040506","ansi256":255},
            "warning":{"rgb":"#070809","ansi256":11},
            "error":{"rgb":"#0a0b0c","ansi256":12}
        }
    })
}

#[test]
fn sync_manages_terminal_palette() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("gitignore-sync");
    run(&path, &["new"], 0);
    let brand = path.join("docs/_assets/brand/brand.json");
    fs::create_dir_all(brand.parent().unwrap()).unwrap();
    fs::write(&brand, palette().to_string()).unwrap();
    let generated = path.join("src/brand.rs");
    assert!(run(&path, &["status"], 1).contains("change src/brand.rs"));
    assert!(!generated.exists());
    run(&path, &["sync"], 0);
    let original = snapshot(&path);
    assert!(run(&path, &["sync"], 0).contains("current"));
    assert_eq!(snapshot(&path), original);
    assert!(
        fs::read_to_string(path.join("scripts/check.sh"))
            .unwrap()
            .contains("zunder status")
    );
    edit(&brand, "75", "209");
    assert!(run(&path, &["status"], 1).contains("change src/brand.rs"));
    run(&path, &["sync"], 0);
    edit(&brand, "209", "75");
    run(&path, &["sync"], 0);
    assert_eq!(snapshot(&path), original);
    fs::write(&generated, "local edits").unwrap();
    let edited = snapshot(&path);
    assert!(run(&path, &["sync"], 1).contains("conflict src/brand.rs"));
    assert_eq!(snapshot(&path), edited);
}

#[test]
fn validate_terminal_before_publishing_any_changes() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let brand = path.join("docs/_assets/brand/brand.json");
    fs::create_dir_all(brand.parent().unwrap()).unwrap();
    fs::write(
        &brand,
        include_str!("../../../docs/_assets/brand/brand.json"),
    )
    .unwrap();
    assert!(run(&path, &["sync"], 0).contains("current"));
    assert!(!path.join("src/brand.rs").exists());
    edit(path.join("Cargo.toml"), "kirchDev/demo", "kirchDev/changed");
    for (pointer, value, field) in [
        (
            "/terminal",
            json!({}),
            "accent, info, success, warning, error",
        ),
        ("/terminal/info/rgb", json!("#ff00"), "terminal.info.rgb"),
        (
            "/terminal/accent/ref",
            json!("colors.missing"),
            "terminal.accent.ref",
        ),
        (
            "/colors/accent/dark",
            json!("#abcdefg"),
            "terminal.accent.ref",
        ),
        (
            "/terminal/error/ansi256",
            json!(256),
            "terminal.error.ansi256",
        ),
        (
            "/terminal/warning/ansi256",
            json!(-1),
            "terminal.warning.ansi256",
        ),
        (
            "/terminal/success/ansi256",
            json!(1.5),
            "terminal.success.ansi256",
        ),
        (
            "/terminal",
            {
                let mut roles = palette()["terminal"].take();
                roles["other"] = json!({});
                roles
            },
            "terminal.other",
        ),
    ] {
        let mut input = palette();
        *input.pointer_mut(pointer).unwrap() = value;
        fs::write(&brand, input.to_string()).unwrap();
        let before = snapshot(&path);
        let message = run(&path, &["sync"], 2);
        assert!(message.contains(field), "{message}");
        assert_eq!(snapshot(&path), before);
    }
}

#[test]
fn compiled_consumer_needs_no_brand_file_and_keeps_each_color_depth_independent() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("gis");
    run(&path, &["new"], 0);
    let brand = path.join("docs/_assets/brand/brand.json");
    fs::create_dir_all(brand.parent().unwrap()).unwrap();
    fs::write(
        path.join("src/main.rs"),
        r#"mod brand;
use zunder::{App, Outcome, Role, Stream};
#[derive(clap::Subcommand)]
enum Tool {
    #[command(flatten)]
    Direct(Commands),
    #[command(subcommand)]
    More(Commands),
}
#[derive(clap::Subcommand)]
enum Commands {
    Show { path: String },
    List { #[arg(short, long)] limit: Option<usize> },
}
fn main() -> std::process::ExitCode {
    App::new("gis", "0.13.0", |_: Tool, globals| {
        let mark = globals.style(Stream::Stdout, Role::Accent, "gis");
        Outcome::Success(format!("{mark} ok\n"))
    }).palette(brand::PALETTE).short_version().run()
}"#,
    )
    .unwrap();

    let build = |source: &serde_json::Value| {
        fs::write(&brand, source.to_string()).unwrap();
        run(&path, &["sync"], 0);
        fs::remove_file(&brand).unwrap();
        assert!(
            Command::new(env!("CARGO"))
                .current_dir(&path)
                .env("CARGO_TARGET_DIR", tmp.path().join("target"))
                .args(["build", "--offline"])
                .status()
                .unwrap()
                .success()
        );
    };
    let invoke = |depth: &str, args: &[&str]| {
        let output = Command::new(tmp.path().join("target/debug/gis"))
            .env_clear()
            .env("NO_COLOR", "1")
            .env("COLORTERM", depth)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success() && output.stderr.is_empty());
        String::from_utf8(output.stdout).unwrap()
    };
    let render = |depth| invoke(depth, &["show", "path", "--color=always"]);
    let mut source = palette();
    build(&source);
    check_usage_errors(&tmp.path().join("target/debug/gis"));
    let rgb = render("truecolor");
    let indexed = render("");
    assert_eq!(rgb, "\x1b[38;2;56;189;248mgis\x1b[0m ok\n");
    assert_eq!(indexed, "\x1b[38;5;75mgis\x1b[0m ok\n");
    assert_eq!(invoke("truecolor", &["show", "path"]), "gis ok\n");
    assert_eq!(invoke("truecolor", &["--color=always", "-v"]), "0.13.0\n");
    source["terminal"]["accent"]["ansi256"] = json!(209);
    build(&source);
    assert_eq!(render("24bit"), rgb);
    let changed = render("");
    assert_eq!(changed, "\x1b[38;5;209mgis\x1b[0m ok\n");
    source["colors"]["accent"]["dark"] = json!("#ff875f");
    build(&source);
    assert_eq!(render(""), changed);
    assert_eq!(render("truecolor"), "\x1b[38;2;255;135;95mgis\x1b[0m ok\n");
}

fn check_usage_errors(bin: &Path) {
    let mut failures = Vec::new();
    for command in [
        &["list"][..],
        &["more", "list"],
        &["show", "path"],
        &["more", "show", "path"],
    ] {
        for unexpected in [&["-x", "10"][..], &["10"]] {
            for (selector, colored) in [
                (&["--color=never"][..], false),
                (&["--json"], false),
                (&["--format", "json"], false),
                (&["--color", "always"], true),
            ] {
                let args = [command, unexpected, selector].concat();
                let output = Command::new(bin)
                    .env_clear()
                    .env(if colored { "NO_COLOR" } else { "FORCE_COLOR" }, "1")
                    .args(&args)
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(2), "{args:?}");
                assert!(output.stdout.is_empty(), "{args:?}");
                let err = String::from_utf8(output.stderr).unwrap();
                assert!(err.contains(unexpected[0]), "{args:?} {err:?}");
                if err.contains('\x1b') != colored {
                    failures.push(args);
                }
            }
        }
    }
    assert!(failures.is_empty(), "wrong diagnostic color: {failures:?}");
}

fn previous_version(value: &str) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    json!(
        Sha256::digest(value)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

#[test]
fn rust_policy_survives_skipped_releases_and_local_edits() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let cargo = path.join("Cargo.toml");
    let toolchain = path.join("rust-toolchain.toml");
    let state = path.join(".zunder/state.json");
    let wanted = fs::read_to_string(&cargo).unwrap();
    assert!(wanted.contains("rust-version = \"1.100.1\""));
    let pin = fs::read_to_string(&toolchain).unwrap();
    assert!(pin.contains("channel = \"1.100.1\""));
    let local = format!("{pin}profile = \"minimal\"\ntargets = [\"wasm32-wasip1\"]\n");
    fs::write(&toolchain, &local).unwrap();
    run(&path, &["status"], 0);
    let current = snapshot(&path);

    // Reproduce a clean, previously generated pair with different versions.
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    for (file, id, value) in [
        (&cargo, "Cargo.toml#package.rust-version", "1.96.0"),
        (
            &toolchain,
            "rust-toolchain.toml#toolchain.channel",
            "1.98.0",
        ),
    ] {
        edit(file, "1.100.1", value);
        old["checksums"][id] = previous_version(value);
    }
    fs::write(&state, old.to_string()).unwrap();
    let stale = snapshot(&path);
    let report = run(&path, &["status"], 1);
    assert!(
        report.contains("change Cargo.toml#package.rust-version"),
        "{report}"
    );
    assert!(
        report.contains("change rust-toolchain.toml#toolchain.channel"),
        "{report}"
    );
    assert_eq!(snapshot(&path), stale);

    edit(&toolchain, "1.98.0", "stable");
    let edited = snapshot(&path);
    for command in ["status", "sync"] {
        assert!(run(&path, &[command], 1).contains("conflict rust-toolchain.toml"));
        assert_eq!(snapshot(&path), edited);
    }
    edit(&toolchain, "stable", "1.98.0");
    run(&path, &["sync"], 0);
    assert_eq!(snapshot(&path), current);
    assert!(run(&path, &["sync"], 0).contains("current"));
    assert_eq!(snapshot(&path), current);
}

fn check_binstall_and_minimum_conflicts(path: &Path, manifest: &str) {
    let cargo = path.join("Cargo.toml");
    let minimum = path.join(manifest);
    let clean = snapshot(path);
    edit(&cargo, "pkg-fmt = \"tgz\"", "pkg-fmt = \"zip\"");
    edit(&minimum, "1.100.1", "1.96.0");
    let edited = snapshot(path);
    for command in ["status", "sync"] {
        let report = run(path, &[command], 1);
        assert_eq!(snapshot(path), edited);
        assert!(report.contains("conflict Cargo.toml#binstall"), "{report}");
        assert!(
            report.contains(&format!("conflict {manifest}#package.rust-version")),
            "{report}"
        );
    }

    edit(&cargo, "pkg-fmt = \"zip\"", "pkg-fmt = \"tgz\"");
    edit(&minimum, "1.96.0", "1.100.1");
    assert!(run(path, &["sync"], 0).contains("current"));
    run(path, &["status"], 0);
    assert_eq!(snapshot(path), clean);
}

#[test]
fn binstall_conflict_reports_root_minimum_too() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    check_binstall_and_minimum_conflicts(&path, "Cargo.toml");
}

#[test]
fn binstall_conflict_reports_member_minimum_too() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new", "--public-key", &key()], 0);
    let member = path.join("crates/extra");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(member.join("src/lib.rs"), "").unwrap();
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"extra\"\nversion = \"0.1.0\"\nrust-version = \"1.100.1\"\n",
    )
    .unwrap();
    let cargo = path.join("Cargo.toml");
    let original = fs::read_to_string(&cargo).unwrap();
    fs::write(
        &cargo,
        format!("{original}\n[workspace]\nmembers = [\"crates/*\"]\nexclude = [\".zunder\"]\n"),
    )
    .unwrap();
    run(&path, &["sync"], 0);
    check_binstall_and_minimum_conflicts(&path, "crates/extra/Cargo.toml");
}

#[test]
fn rust_policy_checks_each_workspace_member() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let cargo = path.join("Cargo.toml");
    let member = path.join("crates/extra");
    fs::create_dir_all(member.join("src")).unwrap();
    fs::write(member.join("src/lib.rs"), "").unwrap();
    let extra = member.join("Cargo.toml");
    fs::write(&extra, "[package]\nname = \"extra\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version.workspace = true\n").unwrap();
    edit(
        &cargo,
        "rust-version = \"1.100.1\"",
        r#"rust-version.workspace = true

[workspace]
members = ["crates/*"]
exclude = [".zunder"]

[workspace.package]
rust-version = "1.100.1""#,
    );
    run(&path, &["sync"], 0);
    run(&path, &["status"], 0);
    let clean = snapshot(&path);
    let state = path.join(".zunder/state.json");
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    old["checksums"]["Cargo.toml#workspace.package.rust-version"] = previous_version("1.95.0");
    fs::write(&state, old.to_string()).unwrap();
    edit(&cargo, "1.100.1", "1.95.0");
    assert!(run(&path, &["sync"], 0).contains("change Cargo.toml#workspace.package.rust-version"));
    assert_eq!(snapshot(&path), clean);

    edit(
        &extra,
        "rust-version.workspace = true",
        "rust-version = \"1.96.0\"",
    );
    let edited = snapshot(&path);
    for command in ["status", "sync"] {
        let report = run(&path, &[command], 1);
        assert!(
            report.contains("conflict crates/extra/Cargo.toml#package.rust-version"),
            "{report}"
        );
        assert_eq!(snapshot(&path), edited);
    }
    edit(
        &extra,
        "rust-version = \"1.96.0\"",
        "rust-version.workspace = true",
    );
    assert!(run(&path, &["sync"], 0).contains("current"));
    assert_eq!(snapshot(&path), clean);
}

#[test]
fn rust_policy_adopts_an_absent_floor_but_protects_a_deletion() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let cargo = path.join("Cargo.toml");
    let state = path.join(".zunder/state.json");
    fs::remove_file(state).unwrap();
    edit(&cargo, "rust-version = \"1.100.1\"\n", "");
    let before = snapshot(&path);
    run(&path, &["status"], 1);
    assert_eq!(snapshot(&path), before);
    run(&path, &["sync"], 0);
    run(&path, &["status"], 0);
    let doc: toml::Table = toml::from_str(&fs::read_to_string(&cargo).unwrap()).unwrap();
    assert_eq!(doc["package"]["rust-version"].as_str(), Some("1.100.1"));
    edit(&cargo, "rust-version = \"1.100.1\"\n", "");
    let deleted = snapshot(&path);
    assert!(run(&path, &["sync"], 1).contains("conflict Cargo.toml#package.rust-version"));
    assert_eq!(snapshot(&path), deleted);
}

#[test]
fn sync_protects_the_site_preset_and_leaves_tool_inputs_alone() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("demo");
    run(&path, &["new"], 0);
    let site = path.join(".zunder/site");
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(site.join("package.json")).unwrap()).unwrap();
    assert_eq!(package["dependencies"]["@kirchdev/duxt"], "0.28.0");
    let config = path.join("site.json");
    fs::write(&config, "owner input").unwrap();
    assert!(run(&path, &["sync"], 0).contains("current"));
    fs::write(site.join("package.json"), "local edit").unwrap();
    assert!(run(&path, &["sync"], 1).contains(".zunder/site/package.json"));
    assert_eq!(
        fs::read_to_string(site.join("package.json")).unwrap(),
        "local edit"
    );
    assert_eq!(fs::read_to_string(config).unwrap(), "owner input");
}

#[test]
fn offline_status_protects_the_generated_reference_and_skill_prose() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("demo");
    run(&root, &["new"], 0);
    let status = run(&root, &["status"], 0);
    assert!(
        status.contains("live command freshness not checked"),
        "{status}"
    );
    for file in ["docs/reference.md", "man/demo.1", "skills/demo/SKILL.md"] {
        let path = root.join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("demo inspect") && text.contains("demo completion"));
        fs::write(&path, text.replace("inspect", "stale")).unwrap();
        let before = snapshot(&root);
        for command in ["status", "sync"] {
            assert!(run(&root, &[command], 1).contains(file));
            assert_eq!(before, snapshot(&root));
        }
        fs::write(path, text).unwrap();
    }
    let skill = root.join("skills/demo/SKILL.md");
    let text = fs::read_to_string(&skill).unwrap();
    fs::write(&skill, format!("local note\n{text}after\n")).unwrap();
    let before = snapshot(&root);
    run(&root, &["status"], 0);
    run(&root, &["sync"], 0);
    assert_eq!(before, snapshot(&root));
}

#[test]
fn refresh_and_read_only_checks_follow_a_flag_rename() {
    use zunder::App;
    use zunder_reference::{check, refresh};
    #[derive(clap::Subcommand)]
    enum Old {
        Inspect {
            #[arg(long)]
            old: bool,
        },
    }
    #[derive(clap::Subcommand)]
    enum Current {
        Inspect {
            #[arg(long)]
            new: bool,
        },
    }
    let old = || App::new("demo", "1.0", |_: Old, _| panic!("dispatch")).completion();
    let current = || App::new("demo", "1.0", |_: Current, _| panic!("dispatch")).completion();
    if std::env::var_os("DEMO_COMPLETE").is_some() {
        let mut bytes = vec![];
        let status = current().run_from(
            ["demo", "--", "demo", "inspect", "--"],
            &mut bytes,
            Vec::new(),
        );
        assert_eq!(status, std::process::ExitCode::SUCCESS);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("--new") && !text.contains("--old"));
        return;
    }
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("demo");
    run(&root, &["new"], 0);
    refresh(&root, &old()).unwrap();
    let skill = root.join("skills/demo/SKILL.md");
    let original = fs::read_to_string(&skill).unwrap();
    let guide = root.join("docs/guide.md");
    fs::write(&guide, "See `demo inspect --old`.").unwrap();
    fs::write(&skill, format!("before\n{original}after\n")).unwrap();
    let before = snapshot(&root);
    check(&root, &old(), &[]).unwrap();
    assert!(
        check(&root, &current(), &[])
            .unwrap_err()
            .to_string()
            .contains("docs/reference.md")
    );
    assert_eq!(before, snapshot(&root));
    for broken in [
        "local prose".into(),
        original.repeat(2),
        original.replace("<!-- zunder:end reference -->", ""),
        original.replace("<!-- zunder:begin reference -->", ""),
        original.replace("--old", "--edit"),
    ] {
        fs::write(&skill, broken).unwrap();
        let before = snapshot(&root);
        let error = refresh(&root, &current()).unwrap_err();
        assert!(
            error.to_string().contains("skills/demo/SKILL.md"),
            "{error}"
        );
        assert_eq!(before, snapshot(&root));
    }
    fs::write(&skill, format!("before\n{original}after\n")).unwrap();
    refresh(&root, &current()).unwrap();
    for file in ["docs/reference.md", "man/demo.1", "skills/demo/SKILL.md"] {
        let text = fs::read_to_string(root.join(file))
            .unwrap()
            .replace(r"\-", "-");
        assert!(text.contains("--new") && !text.contains("--old"), "{file}");
    }
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "refresh_and_read_only_checks_follow_a_flag_rename"
            ])
            .env("DEMO_COMPLETE", "fish")
            .status()
            .unwrap()
            .success()
    );
    let text = fs::read_to_string(&skill).unwrap();
    assert!(text.starts_with("before\n") && text.ends_with("after\n"));
    assert!(
        check(&root, &current(), &[])
            .unwrap_err()
            .to_string()
            .contains("docs/guide.md:1")
    );
    fs::write(&guide, "See `demo inspect --new`.").unwrap();
    let before = snapshot(&root);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| assert_eq!(check(&root, &current(), &[]).unwrap().len(), 1));
        }
    });
    refresh(&root, &current()).unwrap();
    assert_eq!(before, snapshot(&root));
    run(&root, &["status"], 0);
    refresh(&root, &old()).unwrap();
    assert!(fs::read_to_string(&skill).unwrap().contains("--old"));
}

#[test]
fn completion_placeholder_uses_the_displayed_name() {
    #[derive(clap::Subcommand)]
    enum Tool {
        Inspect,
    }
    let app = zunder::App::new("demo", "1.0", |_: Tool, _| panic!("dispatch")).completion();
    let check = |text: &str| zunder_reference::validate(&app, &[], "README.md", text);
    let examples = check("`demo completion <shell>`").unwrap();
    assert!(!examples[0].matches("demo", &["completion".into(), "bash".into()]));
    assert!(check("`demo completion <SHELL>`").is_err());
}

#[test]
fn sync_from_first_release_skips_minors_preserves_conflicts_and_converges() {
    use zunder_reference::writer::checksum;
    let tmp = tempdir().unwrap();
    let archive = include_bytes!("fixtures/demo-0.1.0.tar.gz");
    tar::Archive::new(flate2::read::GzDecoder::new(&archive[..]))
        .unpack(tmp.path())
        .unwrap();
    let path = tmp.path().join("demo");
    let file = ".zunder/site/pnpm-workspace.yaml";
    let managed = path.join(file);
    let state = || -> serde_json::Value {
        serde_json::from_slice(&fs::read(path.join(".zunder/state.json")).unwrap()).unwrap()
    };
    let old = state();
    let original = fs::read(&managed).unwrap();
    assert_eq!(old["generator"], "0.1.0");
    let workflow = ".github/workflows/release.yml";
    let local_job = "  local:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo local\n";
    let release = path.join(workflow);
    let original_workflow = fs::read_to_string(&release).unwrap();
    fs::write(&release, format!("{original_workflow}{local_job}")).unwrap();
    assert_eq!(
        old["checksums"][file],
        checksum(std::str::from_utf8(&original).unwrap())
    );
    fs::write(&managed, "nodeLinker: hoisted\n").unwrap();
    let edited = snapshot(&path);
    for _ in 0..2 {
        assert!(run(&path, &["sync"], 1).contains(&format!("conflict {file}")));
        assert_eq!(snapshot(&path), edited);
    }
    fs::write(&managed, original).unwrap();
    assert!(run(&path, &["sync"], 0).contains(&format!("change {file}")));
    let expected = tmp.path().join("current/demo");
    fs::create_dir(expected.parent().unwrap()).unwrap();
    run(&expected, &["new"], 0);
    let current = state();
    let generated = fs::read_to_string(expected.join(workflow)).unwrap();
    assert_ne!(generated, original_workflow);
    assert_eq!(
        fs::read_to_string(&release).unwrap(),
        format!("{generated}{local_job}")
    );
    assert_ne!(old["revision"], current["revision"]);
    assert_ne!(old["scaffold"], current["scaffold"]);
    assert_ne!(old["checksums"][file], current["checksums"][file]);
    assert_ne!(old["generator"], current["generator"]);
    let version = Command::new(env!("CARGO_BIN_EXE_zunder"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(version.status.success());
    let text = String::from_utf8(version.stdout).unwrap();
    let generator = text.trim().strip_prefix("zunder-cli ").unwrap();
    assert_eq!(current["generator"], generator);
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u64>().unwrap();
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u64>().unwrap();
    assert!(major > 0 || minor >= 3, "the jump from 0.1 must skip 0.2");
    assert_eq!(
        current,
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(expected.join(".zunder/state.json")).unwrap()
        )
        .unwrap()
    );
    for name in [file, ".zunder/site/pnpm-lock.yaml"] {
        let bytes = fs::read(path.join(name)).unwrap();
        assert_eq!(bytes, fs::read(expected.join(name)).unwrap());
        assert_eq!(
            current["checksums"][name],
            checksum(std::str::from_utf8(&bytes).unwrap())
        );
    }
    let upgraded = snapshot(&path);
    assert!(run(&path, &["sync"], 0).contains("current"));
    assert_eq!(snapshot(&path), upgraded);
}
