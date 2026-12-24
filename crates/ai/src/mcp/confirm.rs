//! Before something is deleted, the client asks its user. The question comes with a sealed
//! note, which the client sends back with the answer. The note only fits the same connection,
//! tool, project and arguments, for a while and once. The server keeps only the numbers of
//! those that were answered.

#[cfg(test)]
use std::{collections::BTreeSet, sync::Mutex};

use app_core::secrets::Secrets;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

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

/// Notes that were answered.
pub enum Answered {
    /// In the table `mcp_confirmations`, for all servers together.
    Stored(PgPool),
    #[cfg(test)]
    Kept(Mutex<BTreeSet<Uuid>>),
}

impl Answered {
    /// Whether this is the first answer. Of two at the same time only one is.
    async fn is_first(&self, id: Uuid, end: DateTime<Utc>) -> Result<bool, String> {
        match self {
            Self::Stored(pool) => {
                let add = "INSERT INTO mcp_confirmations (id, expires_at) VALUES ($1, $2)
                    ON CONFLICT DO NOTHING";
                let done = sqlx::query(add).bind(id).bind(end).execute(pool).await;
                let done = done.map_err(|error| {
                    tracing::error!(%error, "a confirmation could not be stored");
                    "Not done: the confirmation could not be checked. Try again."
                })?;
                Ok(done.rows_affected() == 1)
            }
            #[cfg(test)]
            Self::Kept(known) => Ok(known.lock().is_ok_and(|mut known| known.insert(id))),
        }
    }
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
    pub async fn decide(
        &self,
        secrets: &Secrets,
        answered: &Answered,
        parameters: &Value,
    ) -> Result<Decision, String> {
        let note = parameters["requestState"].as_str().unwrap_or_default();
        let note = secrets.open_text(&self.purpose(), note).ok();
        let note = note.and_then(|note| read(&note));
        let answer = &parameters["inputResponses"]["confirm"];
        if let Some((id, end)) = note
            && Utc::now() < end
            && let Some(action) = answer["action"].as_str()
            // A no uses it up as well.
            && answered.is_first(id, end).await?
        {
            let is_yes = action == "accept" && answer["content"]["confirm"] == true;
            return Ok(match is_yes {
                true => Decision::Yes,
                false => Decision::No,
            });
        }
        Ok(Decision::Ask(self.question(secrets)))
    }

    fn question(&self, secrets: &Secrets) -> Value {
        let note = format!("{} {}", Uuid::new_v4(), Utc::now().timestamp() + TIME);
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
            "requestState": secrets.seal_text(&self.purpose(), &note),
        })
    }
}

/// Its number and its end.
fn read(note: &str) -> Option<(Uuid, DateTime<Utc>)> {
    let (id, end) = note.split_once(' ')?;
    let end = DateTime::from_timestamp(end.parse().ok()?, 0)?;
    Some((id.parse().ok()?, end))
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

    fn with_answer(question: &Value, action: &str, confirm: bool) -> Value {
        json!({"requestState": question["requestState"],
            "inputResponses": {"confirm": {"action": action, "content": {"confirm": confirm}}}})
    }

    pub fn answered() -> Answered {
        Answered::Kept(Mutex::default())
    }

    /// With a new memory: whether the note fits, and not whether it was used.
    async fn decide(plan: &Plan<'_>, parameters: &Value) -> Decision {
        let decision = plan.decide(&secrets(), &answered(), parameters).await;
        decision.unwrap()
    }

    async fn ask(plan: &Plan<'_>) -> Value {
        match decide(plan, &json!({})).await {
            Decision::Ask(question) => question,
            _ => panic!("no question"),
        }
    }

    #[tokio::test]
    async fn only_the_same_plan_is_confirmed() {
        let arguments = json!({"id": 7, "more": {"a": 1, "b": [1, 2]}});
        let mine = plan("key", "delete", &arguments);
        let question = ask(&mine).await;
        assert_eq!(question["resultType"], "input_required");
        let text = &question["inputRequests"]["confirm"]["params"]["message"];
        assert!(text.as_str().unwrap().contains("Deletes it."), "{text}");
        let yes = with_answer(&question, "accept", true);
        assert!(matches!(decide(&mine, &yes).await, Decision::Yes));
        let turned: Value =
            serde_json::from_str(r#"{"more": {"b": [1, 2], "a": 1}, "id": 7}"#).unwrap();
        let same = plan("key", "delete", &turned);
        assert!(matches!(decide(&same, &yes).await, Decision::Yes));
        for (action, confirm) in [("accept", false), ("decline", true), ("cancel", false)] {
            let no = with_answer(&question, action, confirm);
            assert!(matches!(decide(&mine, &no).await, Decision::No));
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
            assert!(matches!(decide(&plan, &yes).await, Decision::Ask(_)));
        }
        let id = Uuid::new_v4();
        let old = secrets().seal_text(&mine.purpose(), &format!("{id} 1000"));
        for state in [
            json!(null),
            json!("enc1:AAAA"),
            json!(format!("{id} 1999999999")),
            json!(old),
        ] {
            let mut wrong = yes.clone();
            wrong["requestState"] = state;
            assert!(matches!(decide(&mine, &wrong).await, Decision::Ask(_)));
        }
    }

    #[tokio::test]
    async fn an_answer_counts_once() {
        let arguments = json!({"id": 7});
        let mine = plan("key", "delete", &arguments);
        let (secrets, known) = (secrets(), answered());
        let decide = async |parameters: Value| {
            let decision = mine.decide(&secrets, &known, &parameters).await;
            decision.unwrap()
        };
        let question = ask(&mine).await;
        let yes = with_answer(&question, "accept", true);
        assert!(matches!(decide(yes.clone()).await, Decision::Yes));
        assert!(matches!(decide(yes).await, Decision::Ask(_)));
        // Nor does a yes count after a no.
        let question = ask(&mine).await;
        let no = with_answer(&question, "decline", false);
        assert!(matches!(decide(no).await, Decision::No));
        let yes = with_answer(&question, "accept", true);
        assert!(matches!(decide(yes).await, Decision::Ask(_)));
    }
}
