//! What a destination can be: its inputs, and the message that is made of them.

use app_core::mail::is_address;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::Sha256;
use utoipa::ToSchema;

use crate::template::{self, Escape, text};
use app_core::network::Network;
use app_core::outgoing::{Letter, Message, Request};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    /// One line.
    String,
    /// Several lines.
    Text,
    /// Any JSON, with templates in its texts.
    Json,
    /// An object of texts.
    Dictionary,
    Choice,
}

/// A field of the form.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Input {
    pub key: &'static str,
    pub r#type: InputType,
    pub label: &'static str,
    pub description: &'static str,
    pub required: bool,
    /// Never shown again after it is saved, and used as it is, without templates.
    pub secret: bool,
    #[schema(value_type = Object)]
    pub default: Value,
    /// Instead of `default` if only events of error tracking are sent, or null.
    #[schema(value_type = Object)]
    pub issue_default: Value,
    pub choices: &'static [&'static str],
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub inputs: Vec<Input>,
}

const TEXT: &str = "{person.name} did {event.event}";

/// What happened to an issue.
macro_rules! issue {
    () => {
        "{event.event == '$error_tracking_issue_spiking' ? 'Many more errors than usual' : \
         (event.event == '$error_tracking_issue_reopened' ? 'An error is back' : 'New error')}"
    };
}
macro_rules! issue_link {
    () => {
        "{project.url}/error_tracking/{event.distinct_id}?fingerprint={event.properties.fingerprint}"
    };
}
const ISSUE: &str = concat!(issue!(), ": {event.properties.name}");
const ISSUE_TEXT: &str = concat!(
    issue!(),
    ": {event.properties.name}\n{event.properties.description}\n",
    issue_link!()
);

fn input(key: &'static str, r#type: InputType, label: &'static str) -> Input {
    Input {
        key,
        r#type,
        label,
        description: "",
        required: false,
        secret: false,
        default: Value::Null,
        issue_default: Value::Null,
        choices: &[],
    }
}

impl Input {
    fn required(self) -> Self {
        Self {
            required: true,
            ..self
        }
    }

    fn secret(self) -> Self {
        Self {
            secret: true,
            ..self
        }
    }

    fn about(self, description: &'static str) -> Self {
        Self {
            description,
            ..self
        }
    }

    fn for_issues(self, default: &'static str) -> Self {
        Self {
            issue_default: default.into(),
            ..self
        }
    }

    fn default(self, default: impl Into<Value>) -> Self {
        Self {
            default: default.into(),
            ..self
        }
    }
}

fn hook(about: &'static str) -> Input {
    let url = input("url", InputType::String, "Webhook address");
    url.required().secret().about(about)
}

fn method() -> Input {
    Input {
        choices: &["POST", "PUT", "PATCH", "GET", "DELETE"],
        ..input("method", InputType::Choice, "Method").default("POST")
    }
}

fn address() -> Input {
    input("url", InputType::String, "Address").required()
}

fn headers() -> [Input; 2] {
    let secret = input("secret_headers", InputType::Dictionary, "Secret headers").secret();
    [
        input("headers", InputType::Dictionary, "Headers").default(json!({})),
        secret.about("For access tokens. Hidden after saving, and sent as they are."),
    ]
}

/// All of them, in the order in which they are offered.
pub fn all() -> Vec<Template> {
    use InputType::*;
    let [plain, secret] = headers();
    let chat = |about| {
        vec![
            hook(about),
            input("text", Text, "Message")
                .required()
                .default(TEXT)
                .for_issues(ISSUE_TEXT),
        ]
    };
    vec![
        Template {
            id: "webhook",
            name: "Webhook",
            description: "Sends JSON to an address.",
            inputs: vec![
                address(),
                method(),
                input("body", Json, "Body")
                    .default(json!({"event": "{event}", "person": "{person}"})),
                plain.clone(),
                secret.clone(),
                input("signing_secret", String, "Signing secret")
                    .secret()
                    .about(
                        "Signs each request as in standardwebhooks.com, with the headers \
                         webhook-timestamp and webhook-signature.",
                    ),
            ],
        },
        Template {
            id: "slack",
            name: "Slack",
            description: "Posts to a channel.",
            inputs: vec![
                hook("From an app with incoming webhooks, for one channel."),
                input("text", Text, "Message")
                    .required()
                    .default("*{person.name}* did _{event.event}_")
                    .for_issues(ISSUE_TEXT),
                input("blocks", Json, "Blocks")
                    .about("Optional: a list of Slack's blocks, shown instead of the message."),
            ],
        },
        Template {
            id: "discord",
            name: "Discord",
            description: "Posts to a channel.",
            inputs: vec![
                hook("From the settings of the channel, under Integrations."),
                input("text", Text, "Message")
                    .required()
                    .default("**{person.name}** did {event.event}")
                    .for_issues(ISSUE_TEXT),
            ],
        },
        Template {
            id: "teams",
            name: "Microsoft Teams",
            description: "Posts to a channel.",
            inputs: chat("From a workflow that posts to a channel when a webhook is called."),
        },
        Template {
            id: "email",
            name: "E-mail",
            description: "Sends a mail through the mail server of this installation.",
            inputs: vec![
                input("to", String, "To")
                    .required()
                    .about("Addresses with commas between them."),
                input("subject", String, "Subject")
                    .required()
                    .default("{event.event}")
                    .for_issues(ISSUE),
                input("text", Text, "Text")
                    .required()
                    .default("{person.name} did {event.event} at {event.timestamp}.\n\n{event.url}")
                    .for_issues(ISSUE_TEXT),
            ],
        },
        Template {
            id: "http",
            name: "HTTP request",
            description: "Sends any text to an address, for services with a format of their own.",
            inputs: vec![
                address(),
                method(),
                input("content_type", String, "Content type")
                    .required()
                    .default("application/x-www-form-urlencoded"),
                input("text", Text, "Body").default("event={encodeURLComponent(event.event)}"),
                plain,
                secret,
            ],
        },
        Template {
            id: "mattermost",
            name: "Mattermost",
            description: "Posts to a channel.",
            inputs: chat("From an incoming webhook in the integrations."),
        },
        Template {
            id: "telegram",
            name: "Telegram",
            description: "Sends a message to a chat.",
            inputs: vec![
                input("token", String, "Token of the bot")
                    .required()
                    .secret(),
                input("chat_id", String, "Id of the chat").required(),
                input("text", Text, "Message")
                    .required()
                    .default(TEXT)
                    .for_issues(ISSUE_TEXT),
            ],
        },
        Template {
            id: "ntfy",
            name: "ntfy",
            description: "Sends a notification to phones.",
            inputs: vec![
                address().about("With the topic, such as https://ntfy.sh/my-topic."),
                input("title", String, "Title")
                    .default("{event.event}")
                    .for_issues(ISSUE),
                input("text", Text, "Message")
                    .required()
                    .default(TEXT)
                    .for_issues(ISSUE_TEXT),
                input("token", String, "Access token").secret(),
            ],
        },
    ]
}

pub fn find(id: &str) -> Option<Template> {
    all().into_iter().find(|template| template.id == id)
}

pub fn slack_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Text of an event must not mention everybody, or look like a link to somewhere else.
pub fn markdown_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if "\\*_~`|[]()<>#".contains(character) {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

fn escape_of(template: &str, key: &str) -> Option<Escape> {
    match (template, key) {
        ("slack", "text" | "blocks") => Some(slack_escape),
        ("discord" | "teams" | "mattermost", "text") => Some(markdown_escape),
        _ => None,
    }
}

impl Template {
    /// The receiver can see by the header `webhook-id` that it has a message already. Chat
    /// services and mail servers have nothing like that.
    pub fn has_message_id(&self) -> bool {
        ["webhook", "http"].contains(&self.id)
    }

    /// Checks inputs from the form. The error is the input and what is wrong with it.
    /// Unknown ones are left out.
    pub fn check(
        &self,
        inputs: &Map<String, Value>,
        network: &Network,
    ) -> Result<Map<String, Value>, (&'static str, String)> {
        let mut checked = Map::new();
        for field in &self.inputs {
            let value = inputs.get(field.key).cloned().unwrap_or_default();
            let fail = |message: &str| Err((field.key, message.to_owned()));
            let is_missing = match &value {
                Value::Null => true,
                Value::String(text) => text.trim().is_empty(),
                _ => false,
            };
            if is_missing {
                if field.required {
                    return fail("This field is required.");
                }
                continue;
            }
            match (field.r#type, &value) {
                (InputType::String | InputType::Text, Value::String(_)) | (InputType::Json, _) => {}
                (InputType::Dictionary, Value::Object(items)) => {
                    if !items.values().all(Value::is_string) {
                        return fail("The values must be text.");
                    }
                }
                (InputType::Choice, Value::String(choice)) => {
                    if !field.choices.contains(&choice.as_str()) {
                        return fail("This is not one of the choices.");
                    }
                }
                _ => return fail("This has the wrong type."),
            }
            if !field.secret {
                template::check(&value).map_err(|error| (field.key, error.0))?;
            }
            if let (_, "url", Value::String(url)) = (self.id, field.key, &value) {
                let has_template = !field.secret && url.contains('{');
                if !has_template {
                    network.check(url).map_err(|error| (field.key, error))?;
                }
            }
            checked.insert(field.key.to_owned(), value);
        }
        Ok(checked)
    }

    /// The message for one event. `id` is the same when it is sent again.
    pub fn message(
        &self,
        inputs: &Map<String, Value>,
        globals: &Value,
        id: &str,
    ) -> Result<Message, String> {
        let mut values = Map::new();
        for field in &self.inputs {
            let value = inputs.get(field.key).cloned().unwrap_or_default();
            let value = match field.secret {
                true => value,
                false => template::render(&value, globals, escape_of(self.id, field.key))
                    .map_err(|error| format!("{}: {error}", field.label))?,
            };
            values.insert(field.key.to_owned(), value);
        }
        let word = |key: &str| values.get(key).map(text).unwrap_or_default();
        let list = |key: &str| -> Vec<(String, String)> {
            let items = values.get(key).and_then(Value::as_object);
            let items = items.into_iter().flatten();
            items
                .map(|(name, value)| (name.clone(), text(value)))
                .collect()
        };
        let url = word("url").trim().to_owned();
        Ok(Message::Http(match self.id {
            "email" => return letter(&word("to"), word("subject"), word("text")),
            "slack" => Request::json(url, &slack(&word("text"), values.get("blocks"))),
            "discord" => Request::json(url, &discord(&word("text"))),
            "teams" => Request::json(url, &teams(&word("text"))),
            "mattermost" => Request::json(url, &json!({"text": word("text")})),
            "telegram" => {
                let url = format!("https://api.telegram.org/bot{}/sendMessage", word("token"));
                let text = cut(&word("text"), 4096);
                Request::json(url, &json!({"chat_id": word("chat_id"), "text": text}))
            }
            "ntfy" => {
                let mut headers = vec![("Title".into(), one_line(&word("title")))];
                if !word("token").is_empty() {
                    headers.push(("Authorization".into(), format!("Bearer {}", word("token"))));
                }
                Request {
                    method: "POST".into(),
                    url,
                    headers,
                    body: word("text"),
                }
            }
            _ => {
                let mut headers = list("headers");
                let (body, content_type) = match self.id {
                    "webhook" => {
                        let body = values.get("body").filter(|body| !body.is_null());
                        let body = body.map(Value::to_string).unwrap_or_default();
                        (body, "application/json".to_owned())
                    }
                    _ => (word("text"), word("content_type")),
                };
                headers.insert(0, ("Content-Type".into(), content_type));
                // The same when it is sent again.
                headers.retain(|(name, _)| !name.trim().eq_ignore_ascii_case("webhook-id"));
                headers.push(("webhook-id".into(), id.into()));
                let key = word("signing_secret");
                if !key.is_empty() {
                    headers.extend(signature(&key, id, Utc::now().timestamp(), &body));
                }
                headers.extend(list("secret_headers"));
                let method = match word("method") {
                    method if method.is_empty() => "POST".into(),
                    method => method,
                };
                Request {
                    method,
                    url,
                    headers,
                    body,
                }
            }
        }))
    }
}

pub fn letter(to: &str, subject: String, text: String) -> Result<Message, String> {
    let to = to.split([',', ';']).map(str::trim);
    let to: Vec<String> = to.filter(|to| !to.is_empty()).map(str::to_owned).collect();
    if to.is_empty() {
        return Err("There is no recipient.".into());
    }
    if to.len() > 20 {
        return Err("There are more than 20 recipients.".into());
    }
    if !to.iter().all(|to| is_address(to)) {
        return Err("A recipient is not a valid e-mail address.".into());
    }
    Ok(Message::Mail(Letter {
        to,
        subject: cut(&one_line(&subject), 300),
        text,
        html: None,
    }))
}

pub fn slack(text: &str, blocks: Option<&Value>) -> Value {
    let mut body = json!({"text": cut(text, 30_000)});
    if let Some(blocks) = blocks.filter(|blocks| blocks.is_array()) {
        body["blocks"] = blocks.clone();
    }
    body
}

pub fn discord(text: &str) -> Value {
    json!({"content": cut(text, 2000), "allowed_mentions": {"parse": []}})
}

pub fn teams(text: &str) -> Value {
    // The whole message can have 28 KB. This is how long the text is in JSON.
    let mut room = 25_000_usize;
    let fits = |c: &char| {
        let length = match *c {
            '"' | '\\' | '\n' | '\r' | '\t' => 2,
            c if c.is_ascii_control() => 6,
            c => c.len_utf8(),
        };
        room = room.saturating_sub(length);
        room > 0
    };
    let short: String = text.chars().take_while(fits).collect();
    let text = match short.len() < text.len() {
        true => format!("{short}…"),
        false => short,
    };
    json!({
        "type": "message",
        "attachments": [{
            "contentType": "application/vnd.microsoft.card.adaptive",
            "contentUrl": null,
            "content": {
                "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                "type": "AdaptiveCard",
                "version": "1.2",
                "body": [{"type": "TextBlock", "text": text, "wrap": true}],
            },
        }],
    })
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn cut(text: &str, most: usize) -> String {
    match text.chars().count() > most {
        true => text.chars().take(most - 1).chain(['…']).collect(),
        false => text.to_owned(),
    }
}

/// See standardwebhooks.com.
fn signature(key: &str, id: &str, time: i64, body: &str) -> [(String, String); 2] {
    let raw = key
        .strip_prefix("whsec_")
        .and_then(|key| STANDARD.decode(key).ok());
    let raw = raw.unwrap_or_else(|| key.as_bytes().to_vec());
    let mut mac = Hmac::<Sha256>::new_from_slice(&raw)
        .unwrap_or_else(|_| unreachable!("HMAC takes keys of any length"));
    mac.update(format!("{id}.{time}.{body}").as_bytes());
    let signed = STANDARD.encode(mac.finalize().into_bytes());
    [
        ("webhook-timestamp".into(), time.to_string()),
        ("webhook-signature".into(), format!("v1,{signed}")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn globals() -> Value {
        json!({
            "event": {"event": "<!channel> *x*", "timestamp": "2026-12-22T09:05:07Z", "url": "u",
                "properties": {"n": 1}},
            "person": {"name": "Ann\r\nBcc: x@y.z", "properties": {}},
        })
    }

    fn message(id: &str, inputs: Value) -> Result<Message, String> {
        let template = find(id).unwrap();
        // What the form would send.
        let mut all = Map::new();
        for field in &template.inputs {
            all.insert(field.key.into(), field.default.clone());
        }
        all.extend(inputs.as_object().unwrap().clone());
        let checked = template
            .check(&all, &Network::default())
            .map_err(|(key, error)| format!("{key}: {error}"))?;
        template.message(&checked, &globals(), "id1")
    }

    fn request(id: &str, inputs: Value) -> Request {
        match message(id, inputs).unwrap() {
            Message::Http(request) => request,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn defaults_of_all_templates_work() {
        for template in all() {
            let secrets = json!({"url": "https://a.example/x", "to": "a@b.example",
                "token": "t", "chat_id": "1"});
            message(template.id, secrets).unwrap();
        }
    }

    #[test]
    fn texts_for_issues_work() {
        let event = crate::internal::example("$error_tracking_issue_reopened");
        let globals = json!({"event": {"event": event.event, "distinct_id": "i1",
            "properties": event.properties}, "person": null,
            "project": {"url": "https://a.example/project/1"}});
        let mut texts = 0;
        for template in all() {
            for field in &template.inputs {
                if field.issue_default.is_null() {
                    continue;
                }
                texts += 1;
                template::check(&field.issue_default).unwrap();
                let escape = escape_of(template.id, field.key);
                let text = template::render(&field.issue_default, &globals, escape).unwrap();
                let text = text.as_str().unwrap();
                assert!(text.starts_with("An error is back: TypeError"), "{text}");
                let link = "https://a.example/project/1/error_tracking/i1?fingerprint=example";
                assert_eq!(text.ends_with(link), field.key == "text", "{text}");
            }
        }
        assert_eq!(texts, 9);
    }

    #[test]
    fn a_webhook_has_its_body_and_headers() {
        let found = request(
            "webhook",
            json!({"url": "https://a.example/{event.properties.n}", "method": "PUT",
                "body": {"n": "{event.properties.n}", "list": ["{person.name}"]},
                "headers": {"X-N": "{event.properties.n}"},
                "secret_headers": {"Authorization": "Bearer {x"}, "signing_secret": "s"}),
        );
        assert_eq!(
            (found.method.as_str(), found.url.as_str()),
            ("PUT", "https://a.example/1")
        );
        let body: Value = serde_json::from_str(&found.body).unwrap();
        assert_eq!(body, json!({"n": 1, "list": ["Ann\r\nBcc: x@y.z"]}));
        let header = |name: &str| {
            found
                .headers
                .iter()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
        };
        assert_eq!(
            (header("X-N"), header("Authorization")),
            ("1".into(), "Bearer {x".into())
        );
        assert_eq!(header("webhook-id"), "id1");
        assert!(header("webhook-signature").starts_with("v1,"));
    }

    #[test]
    fn events_cannot_mention_everybody_or_add_recipients() {
        let url = json!({"url": "https://a.example/x", "text": "*{event.event}*"});
        let slack: Value = serde_json::from_str(&request("slack", url.clone()).body).unwrap();
        assert_eq!(slack["text"], "*&lt;!channel&gt; *x**");
        let discord: Value = serde_json::from_str(&request("discord", url).body).unwrap();
        assert_eq!(discord["allowed_mentions"]["parse"], json!([]));
        assert_eq!(discord["content"], "*\\<!channel\\> \\*x\\**");
        let mail = message(
            "email",
            json!({"to": "a@b.example, c@d.example", "subject": "{person.name}"}),
        );
        let Ok(Message::Mail(mail)) = mail else {
            panic!()
        };
        assert_eq!(mail.subject, "Ann  Bcc: x@y.z");
        assert_eq!(mail.to.len(), 2);
        assert!(message("email", json!({"to": "{person.name}"})).is_err());
    }

    /// From the tests of the reference implementation in Go.
    #[test]
    fn signatures_are_those_of_standard_webhooks() {
        let (key, id) = (
            "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw",
            "msg_p5jXN8AQM9LWM0D4loKWxJek",
        );
        let [time, signed] = signature(key, id, 1_614_265_330, r#"{"test": 2432232314}"#);
        assert_eq!(time.1, "1614265330");
        assert_eq!(signed.1, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
    }

    #[test]
    fn long_messages_fit_in_teams() {
        for text in ["é\"\n", "日本", "a", "\u{1}"] {
            let text = text.repeat(30_000);
            let body = teams(&text).to_string();
            assert!((20_000..28_000).contains(&body.len()), "{}", body.len());
            assert!(body.contains('…'));
        }
        assert!(!teams("short").to_string().contains('…'));
    }

    #[test]
    fn wrong_inputs_name_the_field() {
        for (id, inputs, field) in [
            ("webhook", json!({}), "url"),
            ("webhook", json!({"url": "http://10.0.0.1/"}), "url"),
            (
                "webhook",
                json!({"url": "https://a.example", "method": "BREW"}),
                "method",
            ),
            (
                "webhook",
                json!({"url": "https://a.example", "headers": {"a": 1}}),
                "headers",
            ),
            (
                "webhook",
                json!({"url": "https://a.example", "body": {"a": "{nope}"}}),
                "body",
            ),
            (
                "slack",
                json!({"url": "https://a.example", "text": " "}),
                "text",
            ),
        ] {
            let error = message(id, inputs).unwrap_err();
            assert!(error.starts_with(field), "{error}");
        }
    }
}
