#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
fn main() {
    use std::{
        env, fs,
        io::{Read, Write},
        time::Duration,
    };
    use zunder::{App, Outcome};
    use zunder_testing::{Case, Fault, Field, Observation};

    #[derive(clap::Subcommand)]
    enum Tool {
        Read { value: String },
        Write,
    }
    let app = App::new("demo", "1.0", |cmd, _| {
        let Tool::Read { value } = cmd else {
            panic!("write dispatched")
        };
        let mut count = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(env::var_os("COUNT").unwrap())
            .unwrap();
        count.write_all(b"x").unwrap();
        assert_eq!(std::io::stdin().read(&mut [0]).unwrap(), 0);
        Outcome::Success(value)
    });
    if env::var_os("COUNT").is_some() {
        std::process::exit(if app.run() == std::process::ExitCode::SUCCESS {
            0
        } else {
            2
        });
    }

    let tmp = tempfile::tempdir().unwrap();
    let count = tmp.path().join("calls");
    let bin = env::current_exe().unwrap();
    let mut entry = Case::new(
        "demo",
        "read",
        Observation {
            stdout: b"two words".to_vec(),
            ..Default::default()
        },
    );
    entry
        .env
        .insert("COUNT".into(), count.to_str().unwrap().into());
    entry.args = vec!["read".into(), "two words".into()];
    entry.timeout = Duration::from_secs(2);
    let check = |text: &str| zunder_testing::check_examples(&app, &["d"], "README.md", text);
    let unapproved =
        check("`demo write` `d read 'two words'` `demo read other` `demo read <VALUE>`").unwrap();
    assert!(!entry.run_read_only(&bin, &unapproved).unwrap());
    assert!(check("`demo read x --old`").is_err());
    assert!(!count.exists());
    let approved = check("`demo read 'two words'` `demo read 'two words'`").unwrap();
    entry.env.insert(
        "XDG_CACHE_HOME".into(),
        tmp.path().join("shared").to_str().unwrap().into(),
    );
    assert_eq!(
        entry.run_read_only(&bin, &approved).unwrap_err().fault,
        Fault::Input
    );
    assert!(!count.exists());
    entry.env.remove("XDG_CACHE_HOME");
    assert!(entry.run_read_only(&bin, &approved).unwrap());
    assert_eq!(fs::read(&count).unwrap(), b"x");
    let mut wrong = Case::new(
        "demo",
        "wrong exit",
        Observation {
            status: 1,
            stdout: b"two words".to_vec(),
            ..Default::default()
        },
    );
    wrong.args = entry.args;
    wrong.env = entry.env;
    assert_eq!(
        wrong.run_read_only(&bin, &approved).unwrap_err().fault,
        Fault::Drift(vec![Field::Status])
    );
}
