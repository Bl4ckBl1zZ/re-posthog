//! Before something is deleted, the client asks its user. The server keeps nothing for it:
//! the question comes with a sealed note, which the client sends back with the answer. The
//! note only fits the same connection, tool, project and arguments, and only for a while.

use app_core::secrets::Secrets;
use chrono::Utc;
use serde_json::{Value, json};

/// Seconds that the user has.
const TIME: i64 = 10 * 60;
/// Letters of the arguments in the question.
const SHOWN: usize = 600;

/// What is about to happen, and who wants it.
pub(super) struct Plan<'a> {
    /// Id of the key, or of the connection of an app.
    pub key: &'a str,
    pub tool: &'a str,
    pub about: &'a str,
    pub project: Option<&'a str>,
    pub arguments: &'a Value,
}

pub(super) enum Decision {
    Yes,
    No,
    /// The result to send instead: a question.
    Ask(Value),
}

impl Plan<'_> {
    /// The note can only be opened with the same text.
    fn purpose(&self) -> String {
        let project = self.project.unwrap_or_default();
        let parts = [self.key, self.tool, project, &sorted(self.arguments)];
        // As JSON, so that no two plans give the same text.
        format!("mcp confirm {}", json!(parts))
    }

    /// `parameters` are those of the message, with the answer of the user if there is one.
    pub fn decide(&self, secrets: &Secrets, parameters: &Value) -> Decision {
        let note = parameters["requestState"].as_str().unwrap_or_default();
        let end = secrets.open_text(&self.purpose(), note).ok();
        let end = end.and_then(|end| end.parse::<i64>().ok());
        let answer = &parameters["inputResponses"]["confirm"];
        if end.is_some_and(|end| Utc::now().timestamp() < end) {
            match answer["action"].as_str() {
                Some("accept") if answer["content"]["confirm"] == true => return Decision::Yes,
                Some(_) => return Decision::No,
                None => {}
            }
        }
        Decision::Ask(self.question(secrets))
    }

    fn question(&self, secrets: &Secrets) -> Value {
        let end = (Utc::now().timestamp() + TIME).to_string();
        let arguments = self.arguments.to_string();
        let shown: String = arguments.chars().take(SHOWN).collect();
        let rest = if shown.len() < arguments.len() {
            "…"
        } else {
            ""
        };
        let project = match self.project {
            Some(project) => format!("\nProject: {project}"),
            None => String::new(),
        };
        let (tool, about) = (self.tool, self.about);
        let message = format!("{about}\n\nTool: {tool}{project}\nWith: {shown}{rest}");
        let question = json!({
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "message": message,
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "confirm": {"type": "boolean", "title": "Yes, do it", "default": false},
                    },
                    "required": ["confirm"],
                },
            },
        });
        json!({
            "resultType": "input_required",
            "inputRequests": {"confirm": question},
            "requestState": secrets.seal_text(&self.purpose(), &end),
        })
    }
}

/// The same text for the same value: a client may send the fields in another order.
fn sorted(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(name, _)| *name);
            let fields = fields.into_iter();
            let fields = fields.map(|(name, value)| format!("{}:{}", json!(name), sorted(value)));
            format!("{{{}}}", fields.collect::<Vec<_>>().join(","))
        }
        Value::Array(list) => {
            format!(
                "[{}]",
                list.iter().map(sorted).collect::<Vec<_>>().join(",")
            )
        }
        value => value.to_string(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) mod tests {
    use super::*;

    /// 32 bytes in base64.
    pub fn secrets() -> Secrets {
        Secrets::new("AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=").unwrap()
    }

    fn plan<'a>(key: &'a str, tool: &'a str, arguments: &'a Value) -> Plan<'a> {
        Plan {
            key,
            tool,
            about: "Deletes it.",
            project: Some("1"),
            arguments,
        }
    }

    fn answered(question: &Value, action: &str, confirm: bool) -> Value {
        json!({"requestState": question["requestState"],
            "inputResponses": {"confirm": {"action": action, "content": {"confirm": confirm}}}})
    }

    #[test]
    fn only_the_same_plan_is_confirmed() {
        let secrets = secrets();
        let arguments = json!({"id": 7, "more": {"a": 1, "b": [1, 2]}});
        let mine = plan("key", "delete", &arguments);
        let Decision::Ask(question) = mine.decide(&secrets, &json!({})) else {
            panic!("no question");
        };
        assert_eq!(question["resultType"], "input_required");
        let text = &question["inputRequests"]["confirm"]["params"]["message"];
        assert!(text.as_str().unwrap().contains("Deletes it."), "{text}");
        let yes = answered(&question, "accept", true);
        assert!(matches!(mine.decide(&secrets, &yes), Decision::Yes));
        let turned: Value =
            serde_json::from_str(r#"{"more": {"b": [1, 2], "a": 1}, "id": 7}"#).unwrap();
        let same = plan("key", "delete", &turned);
        assert!(matches!(same.decide(&secrets, &yes), Decision::Yes));
        for (action, confirm) in [("accept", false), ("decline", true), ("cancel", false)] {
            let no = answered(&question, action, confirm);
            assert!(matches!(mine.decide(&secrets, &no), Decision::No));
        }

        // Of someone else, for something else, or made up.
        let other = json!({"id": 8});
        for plan in [
            plan("other", "delete", &arguments),
            plan("key", "drop", &arguments),
            plan("key", "delete", &other),
            Plan {
                project: Some("2"),
                ..plan("key", "delete", &arguments)
            },
        ] {
            assert!(matches!(plan.decide(&secrets, &yes), Decision::Ask(_)));
        }
        for state in [json!(null), json!("enc1:AAAA"), json!("1999999999")] {
            let mut made_up = yes.clone();
            made_up["requestState"] = state;
            assert!(matches!(mine.decide(&secrets, &made_up), Decision::Ask(_)));
        }
        let old = secrets.seal_text(&mine.purpose(), "1000");
        let mut late = yes;
        late["requestState"] = old.into();
        assert!(matches!(mine.decide(&secrets, &late), Decision::Ask(_)));
    }
}
