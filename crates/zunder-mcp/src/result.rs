use crate::{Server, document, failure};
use serde_json::{Value, json};

pub(crate) const BUDGET: usize = 48 * 1024;

impl Server<'_> {
    pub(crate) fn report(&self, code: Option<i32>, bytes: &[u8], modern: bool) -> Value {
        let Some(doc) = code.and_then(|status| document::envelope(bytes, status)) else {
            let mut failed =
                failure("Invalid or missing v1 result. The command may have had effects.");
            failed["_meta"]["exitCode"] = json!(code);
            return failed;
        };
        let text = doc.to_string();
        let mut body = json!({
            "isError": doc["ok"] == false,
            "_meta":{"exitCode":code},
            "content":[{"type":"text","text":""}]
        });
        self.decorate(&mut body, modern);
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
