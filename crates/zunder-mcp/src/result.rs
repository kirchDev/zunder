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
