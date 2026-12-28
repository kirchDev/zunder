use std::io::{self, ErrorKind, Read};
use zunder_term::{ReportOptions, Reporter};

struct Forbidden;
impl Read for Forbidden {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        panic!("stdin belongs to the caller")
    }
}

fn interactive() -> ReportOptions<'static> {
    ReportOptions {
        stdin_terminal: true,
        stderr_terminal: true,
        ..Default::default()
    }
}

#[test]
fn disabled_prompts_neither_write_nor_read() {
    for options in [
        ReportOptions {
            ci: true,
            ..interactive()
        },
        ReportOptions {
            mcp: true,
            ..interactive()
        },
        ReportOptions {
            json: true,
            ..interactive()
        },
        ReportOptions {
            no_input: true,
            ..interactive()
        },
        ReportOptions {
            stdin_terminal: false,
            ..interactive()
        },
        ReportOptions {
            stderr_terminal: false,
            ..interactive()
        },
    ] {
        let mut bytes = vec![];
        let mut reporter = Reporter::new(&mut bytes, options).unwrap();
        assert!(!reporter.confirm(&mut Forbidden, "Proceed?").unwrap());
        assert!(bytes.is_empty());
    }
}

#[test]
fn interactive_confirmation_requires_one_complete_answer_and_never_echoes_it() {
    for (answer, expected) in [
        ("yes\nnext", true),
        ("yes\r\n", true),
        ("no\n", false),
        ("", false),
        ("yes", false),
        ("secret-answer\n", false),
    ] {
        let mut bytes = vec![];
        let mut input = answer.as_bytes();
        let mut reporter = Reporter::new(
            &mut bytes,
            ReportOptions {
                sensitive: &[std::ffi::OsStr::new("token")],
                quiet: true,
                ..interactive()
            },
        )
        .unwrap();
        assert_eq!(
            reporter.confirm(&mut input, "Update token\n?").unwrap(),
            expected
        );
        if answer.ends_with("next") {
            assert_eq!(input, b"next");
        }
        assert_eq!(bytes, b"Update [redacted]\\n? [yes/no] ");
    }
}

#[test]
fn interruption_and_stderr_failure_cannot_authorize() {
    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(ErrorKind::Interrupted.into())
        }
    }
    let mut reporter = Reporter::new(Vec::new(), interactive()).unwrap();
    assert_eq!(
        reporter
            .confirm(&mut Interrupted, "Update?")
            .unwrap_err()
            .kind(),
        ErrorKind::Interrupted
    );

    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let mut reporter = Reporter::new(writer, interactive()).unwrap();
    assert_eq!(
        reporter
            .confirm(&mut Forbidden, "Update?")
            .unwrap_err()
            .kind(),
        ErrorKind::BrokenPipe
    );
    assert_eq!(
        reporter.progress("fetch").unwrap_err().kind(),
        ErrorKind::BrokenPipe
    );
    assert_eq!(
        reporter
            .log(zunder_term::Level::Error, "failed")
            .unwrap_err()
            .kind(),
        ErrorKind::BrokenPipe
    );
}

#[test]
fn only_complete_bumpthis_answers_authorize_even_in_ci() {
    use std::io::Write;
    for (answer, expected) in [
        (b"yes\n".as_slice(), true),
        (b"yes\r\n", true),
        (b"wrong\n", false),
        (b"yes", false),
        (b"yes\r", false),
        (b"yes!\n", false),
        (b"", false),
    ] {
        for ci in [true, false] {
            let (mut pipe, mut writer) = io::pipe().unwrap();
            writer.write_all(answer).unwrap();
            drop(writer);
            let mut bytes = vec![];
            let mut reporter = Reporter::new(
                &mut bytes,
                ReportOptions {
                    ci,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(reporter.confirm_bumpthis_pipe(&mut pipe).unwrap(), expected);
            assert!(bytes.is_empty());
        }
    }
}

#[test]
fn silent_or_stalled_pipe_times_out_without_leaving_a_reader() {
    use std::io::Write;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    for prefix in [b"".as_slice(), b"yes"] {
        let (mut input, mut writer) = io::pipe().unwrap();
        writer.write_all(prefix).unwrap();
        let (send, receive) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut bytes = vec![];
            let mut reporter = Reporter::new(&mut bytes, ReportOptions::default()).unwrap();
            let start = Instant::now();
            let accepted = reporter.confirm_bumpthis_pipe(&mut input).unwrap();
            send.send((input, start.elapsed(), accepted, bytes))
                .unwrap();
        });
        let (mut input, elapsed, accepted, bytes) =
            receive.recv_timeout(Duration::from_secs(3)).unwrap();
        worker.join().unwrap();
        assert!(!accepted);
        assert!(bytes.is_empty());
        assert!(elapsed >= Duration::from_millis(900));
        writer.write_all(b"later").unwrap();
        drop(writer);
        let mut rest = Vec::new();
        input.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"later");
    }
}

#[test]
fn protocol_and_disabled_input_remain_untouched_even_for_bumpthis() {
    use std::io::Write;
    for options in [
        ReportOptions {
            no_input: true,
            ..Default::default()
        },
        ReportOptions {
            json: true,
            ..Default::default()
        },
        ReportOptions {
            mcp: true,
            ..Default::default()
        },
        interactive(),
    ] {
        let (mut input, mut writer) = io::pipe().unwrap();
        writer.write_all(b"yes\nframe\n").unwrap();
        drop(writer);
        let mut bytes = vec![];
        let mut reporter = Reporter::new(&mut bytes, options).unwrap();
        assert!(!reporter.confirm_bumpthis_pipe(&mut input).unwrap());
        let mut rest = vec![];
        input.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"yes\nframe\n");
        assert!(bytes.is_empty());
    }
}

#[test]
fn the_suffix_of_a_refused_answer_cannot_authorize_another_prompt() {
    let mut reporter = Reporter::new(Vec::new(), interactive()).unwrap();
    let mut input = &b"nyes\n"[..];
    assert!(!reporter.confirm(&mut input, "First?").unwrap());
    assert!(!reporter.confirm(&mut input, "Second?").unwrap());
}

#[test]
fn redirected_files_are_not_confirmation_pipes() {
    use std::io::Seek;
    let mut file = std::fs::File::open("Cargo.toml").unwrap();
    let mut reporter = Reporter::new(Vec::new(), ReportOptions::default()).unwrap();
    assert!(!reporter.confirm_bumpthis_pipe(&mut file).unwrap());
    assert_eq!(file.stream_position().unwrap(), 0);
}
