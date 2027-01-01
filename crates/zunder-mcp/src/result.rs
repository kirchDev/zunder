use crate::{Session, document, failure};
use serde_json::{Value, json};

pub(crate) const BUDGET: usize = 48 * 1024;

impl Session<'_> {
    pub(crate) fn report(
        &self,
        code: Option<i32>,
        stdout: impl std::io::Read,
        modern: bool,
    ) -> Value {
        let Some(report) = code.and_then(|status| document::envelope(stdout, status)) else {
            let mut failed =
                failure("Invalid or missing v1 result. The command may have had effects.");
            if !self.compact {
                failed["_meta"]["exitCode"] = json!(code);
            }
            return failed;
        };
        let mut body = json!({
            "isError": matches!(code, Some(2 | 130)),
            "content":[{"type":"text","text":"Result truncated (incomplete)."}]
        });
        if !self.compact {
            body["_meta"]["exitCode"] = json!(code);
        }
        self.decorate(&mut body, modern);
        let document::Report::Complete(doc) = report else {
            return body;
        };
        let text = doc.to_string();
        // Count the actual wire bytes, including JSON escaping and metadata.
        if text.len() <= BUDGET / 2 {
            body["structuredContent"] = doc;
            body["content"][0]["text"] = json!(text);
            if body.to_string().len() <= BUDGET {
                return body;
            }
            body.as_object_mut().unwrap().remove("structuredContent");
        }
        let preview = &text[..text.floor_char_boundary(8192.min(text.len()))];
        body["content"][0]["text"] = json!(format!(
            "Result truncated (incomplete). Narrow the request.\n{preview}…"
        ));
        if body.to_string().len() > BUDGET {
            body["content"][0]["text"] = json!("Result truncated (incomplete).");
        }
        body
    }
}

impl Session<'_> {
    pub(crate) fn present(
        &self,
        output: crate::process::Output,
        tool: Option<usize>,
        modern: bool,
    ) -> Value {
        use std::io::Read;
        let Some(index) = tool else {
            return self.report(output.code, output.stdout, modern);
        };
        let Some(code) = output.code else {
            return failure("Command was interrupted. It may have had effects.");
        };
        // A compatibility presenter may summarize a larger report by entries.
        // Validate the entire document first, including its exit-code contract.
        let report = document::envelope_with_budget(
            output.stdout,
            code,
            crate::process::MAX_READ_OUTPUT as usize,
        );
        let Some(document::Report::Complete(document)) = report else {
            return failure(&format!(
                "Invalid or missing v1 report (exit code {code}). The command may have had effects."
            ));
        };
        let tool = &self.commands[index];
        // The fixed route can end in options. Additional subcommands may be
        // selected by the typed binder, but cannot change the declared root.
        let mut words = document["command"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace();
        if !tool
            .command
            .iter()
            .take_while(|word| !word.starts_with('-'))
            .all(|word| words.next() == Some(*word))
        {
            return failure("The child reported a different command. It may have had effects.");
        }
        let mut stderr = Vec::new();
        if output
            .stderr
            .take(64 * 1024)
            .read_to_end(&mut stderr)
            .is_err()
        {
            return failure("Could not read diagnostics. The command may have had effects.");
        }
        let mut body = (tool.present)(
            crate::ChildReport {
                code,
                document,
                stderr,
            },
            modern,
        );
        if !body["isError"].is_boolean()
            || !body["content"].is_array()
            || (matches!(code, 2 | 130) && body["isError"] != true)
        {
            return failure("Invalid presentation of the command result");
        }
        self.decorate(&mut body, modern);
        if body.to_string().len() > BUDGET {
            body.as_object_mut().unwrap().remove("structuredContent");
            if body.to_string().len() > BUDGET {
                body = json!({"isError":body["isError"],"content":[{"type":"text","text":"Result truncated (incomplete). Narrow the request."}]});
            }
        }
        body
    }
}
