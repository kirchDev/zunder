use std::io::{self, ErrorKind, Write};
use zunder_term::{CheckedWriter, Delivery, Stream};

struct Sink {
    bytes: Vec<u8>,
    writes: std::vec::IntoIter<io::Result<usize>>,
    flush: Option<io::Result<()>>,
}

impl Sink {
    fn new(writes: Vec<io::Result<usize>>, flush: io::Result<()>) -> Self {
        Self {
            bytes: Vec::new(),
            writes: writes.into_iter(),
            flush: Some(flush),
        }
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.writes.next().expect("unexpected write")?;
        self.bytes.extend_from_slice(&buf[..n.min(buf.len())]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush.take().expect("unexpected flush")
    }
}

#[test]
fn short_and_interrupted_writes_resume_at_the_first_unwritten_byte() {
    for stream in [Stream::Stdout, Stream::Stderr] {
        let mut sink = Sink::new(
            vec![Ok(2), Err(ErrorKind::Interrupted.into()), Ok(3)],
            Ok(()),
        );
        let mut writer = CheckedWriter::new(stream, &mut sink);
        assert_eq!(writer.write_all(b"").unwrap(), Delivery::Complete);
        assert_eq!(writer.write_all(b"abcde").unwrap(), Delivery::Complete);
        assert_eq!(writer.flush().unwrap(), Delivery::Complete);
        assert_eq!(sink.bytes, b"abcde");
        assert!(sink.flush.is_none());
    }
}

#[test]
fn broken_stdout_stays_closed_without_changing_the_command_result() {
    for during_flush in [true, false] {
        for status in [0, 1, 2, 130] {
            let mut sink = if during_flush {
                Sink::new(vec![Ok(4)], Err(ErrorKind::BrokenPipe.into()))
            } else {
                Sink::new(vec![Ok(2), Err(ErrorKind::BrokenPipe.into())], Ok(()))
            };
            let mut writer = CheckedWriter::new(Stream::Stdout, &mut sink);
            let mut run = || -> io::Result<i32> {
                let sent = writer.write_all(b"data")?;
                assert_eq!(sent == Delivery::Complete, during_flush);
                assert_eq!(writer.flush()?, Delivery::Closed);
                assert_eq!(writer.write_all(b"more")?, Delivery::Closed);
                assert_eq!(writer.flush()?, Delivery::Closed);
                Ok(status)
            };
            assert_eq!(run().unwrap(), status);
            assert_eq!(sink.bytes, &b"data"[..if during_flush { 4 } else { 2 }]);
            assert_eq!(sink.flush.is_none(), during_flush);
        }
    }
}

#[test]
fn other_errors_propagate_without_replaying_a_prefix() {
    for (stream, kind) in [
        (Stream::Stderr, ErrorKind::BrokenPipe),
        (Stream::Stderr, ErrorKind::PermissionDenied),
        (Stream::Stdout, ErrorKind::PermissionDenied),
    ] {
        let mut sink = Sink::new(vec![Ok(2), Err(kind.into())], Err(kind.into()));
        let mut writer = CheckedWriter::new(stream, &mut sink);
        assert_eq!(writer.write_all(b"abc").unwrap_err().kind(), kind);
        assert_eq!(writer.flush().unwrap_err().kind(), kind);
        assert_eq!(sink.bytes, b"ab");
    }
}

#[test]
fn invalid_counts_and_stalled_writes_fail_without_panicking() {
    for stream in [Stream::Stdout, Stream::Stderr] {
        for (n, kind) in [(0, ErrorKind::WriteZero), (4, ErrorKind::InvalidData)] {
            let sink = Sink::new(vec![Ok(n)], Ok(()));
            assert_eq!(
                CheckedWriter::new(stream, sink)
                    .write_all(b"abc")
                    .unwrap_err()
                    .kind(),
                kind
            );
        }
    }
}

#[test]
fn early_reader_exit_does_not_close_stderr_or_stop_work() {
    let (reader, pipe) = io::pipe().unwrap();
    drop(reader);
    let mut out = CheckedWriter::new(Stream::Stdout, pipe);
    let mut diagnostics = Vec::new();
    let mut err = CheckedWriter::new(Stream::Stderr, &mut diagnostics);
    assert_eq!(out.write_all(b"result").unwrap(), Delivery::Closed);
    assert_eq!(err.write_all(b"failure").unwrap(), Delivery::Complete);
    assert_eq!(err.flush().unwrap(), Delivery::Complete);
    assert_eq!(diagnostics, b"failure");
}
