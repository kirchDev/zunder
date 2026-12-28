use clap::Command;
use serde::Serialize;
use serde_json::json;
use std::io::Write;
use zunder_diagnostic::Diagnostic;
use zunder_output::{Json, Outcome, Output, with_output};
use zunder_term::{CheckedWriter, Stream};

fn deliver(data: impl Serialize, stdout: impl Write) -> Result<u8, Diagnostic> {
    let matches = with_output(Command::new("tool"))
        .try_get_matches_from(["tool", "--json"])
        .unwrap();
    Output::Formatted {
        default: "human",
        extra: &[],
        json: Json::New,
    }
    .run(
        &matches,
        "check",
        &mut CheckedWriter::new(Stream::Stdout, stdout),
        || Outcome {
            status: 1,
            result: Ok(data),
        },
        |_, _| unreachable!(),
    )
}

#[test]
fn encoding_or_shape_failure_writes_nothing() {
    let mut stdout = Vec::new();
    let invalid_key = std::collections::BTreeMap::from([((1, 2), 3)]);
    assert_eq!(
        deliver(invalid_key, &mut stdout).unwrap_err().code,
        "output.encode"
    );
    assert_eq!(
        deliver(json!([1, 2]), &mut stdout).unwrap_err().code,
        "output.encode"
    );
    assert!(stdout.is_empty());
}

#[test]
fn closing_the_reader_preserves_the_finding_status() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    assert_eq!(deliver(json!({}), writer).unwrap(), 1);
}

struct ShortWriter {
    bytes: Vec<u8>,
    fail_after: usize,
}

impl Write for ShortWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len() >= self.fail_after {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let count = buf.len().min(3);
        self.bytes.extend_from_slice(&buf[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::WriteZero.into())
    }
}

#[test]
fn short_writes_resume_and_write_or_flush_errors_never_replay_output() {
    let doc = b"{\"command\":\"check\",\"data\":{},\"ok\":true,\"schemaVersion\":1}\n";
    for fail_after in [0, 6, usize::MAX] {
        let mut writer = ShortWriter {
            bytes: Vec::new(),
            fail_after,
        };
        let error = deliver(json!({}), &mut writer).unwrap_err();
        assert_eq!(error.code, "output.write");
        assert_eq!(writer.bytes, doc[..fail_after.min(doc.len())]);
    }
}
