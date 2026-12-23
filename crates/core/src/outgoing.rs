//! Messages to other services, over HTTP or as mails. See [`crate::network`] for the
//! addresses that are refused.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, RETRY_AFTER, USER_AGENT};

use crate::config::Config;
use crate::mail::{Fate, Mail, Mailer, SmtpMailer};
use crate::network::{Client, Network, PRIVATE, Redirects, is_refused};

const TIMEOUT: Duration = Duration::from_secs(15);
/// Of the answer, to show it.
const KEPT: usize = 1000;

/// Something to send, ready made.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Http(Request),
    Mail(Letter),
}

/// One mail to several people, each of whom gets their own.
#[derive(Debug, Clone, PartialEq)]
pub struct Letter {
    pub to: Vec<String>,
    pub subject: String,
    pub text: String,
    pub html: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn json(url: impl Into<String>, body: &serde_json::Value) -> Self {
        Self {
            method: "POST".into(),
            url: url.into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string(),
        }
    }
}

/// How it ended. The texts are for the people of the project.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub status_code: Option<u16>,
    /// Start of the answer.
    pub body: String,
    pub error: Option<Failure>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub message: String,
    /// Trying again can help.
    pub is_temporary: bool,
    /// The other side may have got it, so trying again can make two.
    pub may_have_arrived: bool,
    pub retry_after: Option<Duration>,
}

impl Failure {
    pub fn lasting(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            is_temporary: false,
            may_have_arrived: false,
            retry_after: None,
        }
    }

    pub fn temporary(message: impl Into<String>) -> Self {
        Self {
            is_temporary: true,
            ..Self::lasting(message)
        }
    }
}

impl From<Failure> for Outcome {
    fn from(error: Failure) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub struct Sender {
    /// One for each setting, of which a server has only one, so that connections are
    /// used again.
    clients: Mutex<HashMap<Network, Client>>,
    mailer: tokio::sync::OnceCell<Option<SmtpMailer>>,
}

/// One for the process.
pub fn sender() -> &'static Sender {
    static SENDER: std::sync::LazyLock<Sender> = std::sync::LazyLock::new(Sender::default);
    &SENDER
}

impl Sender {
    pub async fn send(&self, config: &Config, message: &Message) -> Outcome {
        match message {
            Message::Http(request) => self.http(config, request).await,
            Message::Mail(mail) => self.mail(config, mail).await,
        }
    }

    fn client(&self, network: Network) -> Result<Client, Failure> {
        let mut clients = self.clients.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = clients.get(&network) {
            return Ok(client.clone());
        }
        let client = network.client(TIMEOUT, Redirects::Refused);
        let client =
            client.map_err(|_| Failure::temporary("This server cannot send requests now."))?;
        clients.insert(network, client.clone());
        Ok(client)
    }

    async fn http(&self, config: &Config, request: &Request) -> Outcome {
        match self.try_http(config, request).await {
            Ok(outcome) => outcome,
            Err(failure) => failure.into(),
        }
    }

    async fn try_http(&self, config: &Config, request: &Request) -> Result<Outcome, Failure> {
        let client = self.client(config.network())?;
        let (client, url) = client.to(&request.url).map_err(Failure::lasting)?;
        let method = reqwest::Method::from_bytes(request.method.as_bytes());
        let method = method.map_err(|_| Failure::lasting("The method is not valid."))?;
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static("analytics-destinations"),
        );
        for (name, value) in &request.headers {
            let bad = |_| Failure::lasting(format!("The header `{name}` is not valid."));
            let parsed = HeaderName::from_bytes(name.trim().as_bytes()).map_err(|_| bad(()))?;
            // They describe the connection, which is ours.
            if ["host", "content-length", "transfer-encoding", "connection"]
                .contains(&parsed.as_str())
            {
                continue;
            }
            let value = HeaderValue::from_str(value.trim()).map_err(|_| bad(()))?;
            headers.insert(parsed, value);
        }
        let mut call = client.request(method.clone(), url).headers(headers);
        if method != reqwest::Method::GET && method != reqwest::Method::HEAD {
            call = call.body(request.body.clone());
        }
        let mut answer = call.send().await.map_err(|error| describe(&error))?;
        let status = answer.status();
        let retry_after = answer.headers().get(RETRY_AFTER).and_then(retry_after);
        let mut body = vec![];
        while let Ok(Some(part)) = answer.chunk().await {
            body.extend_from_slice(&part[..part.len().min(KEPT - body.len())]);
            if body.len() >= KEPT {
                break;
            }
        }
        let body = String::from_utf8_lossy(&body).replace('\0', "\u{fffd}");
        let error = (!status.is_success()).then(|| {
            let is_temporary =
                status.is_server_error() || [408, 425, 429].contains(&status.as_u16());
            let what = if status.is_redirection() {
                "The address redirects to another one, which is not followed"
            } else {
                "The other side refused it"
            };
            Failure {
                message: format!("{what}: status {}.", status.as_u16()),
                is_temporary,
                // With 503 it says that it did nothing.
                may_have_arrived: status.is_server_error() && status.as_u16() != 503,
                retry_after,
            }
        });
        Ok(Outcome {
            status_code: Some(status.as_u16()),
            body,
            error,
        })
    }

    async fn mail(&self, config: &Config, mail: &Letter) -> Outcome {
        let mailer = self.mailer.get_or_init(async || {
            let email = config.email.as_ref()?;
            SmtpMailer::new(&email.smtp_url.0, &email.from).ok()
        });
        let Some(mailer) = mailer.await else {
            let message = "This server has no mail server. Set SMTP_URL and EMAIL_FROM.";
            return Failure::lasting(message).into();
        };
        if mail.to.is_empty() {
            return Failure::lasting("There is no recipient.").into();
        }
        let mut failed = None;
        for to in &mail.to {
            let sent = mailer.send(Mail {
                to: to.clone(),
                subject: mail.subject.clone(),
                text: mail.text.clone(),
                html: mail.html.clone(),
            });
            if let Err(error) = sent.await {
                failed = Some(error);
            }
        }
        match failed {
            None => Outcome::default(),
            // Again for several people would be a second mail for some of them.
            Some(error) if mail.to.len() > 1 || error.fate == Fate::Refused => {
                Failure::lasting(error.to_string()).into()
            }
            Some(error) => Failure {
                may_have_arrived: error.fate == Fate::Unknown,
                ..Failure::temporary(error.to_string())
            }
            .into(),
        }
    }
}

/// Without the address, which can hold a secret.
fn describe(error: &reqwest::Error) -> Failure {
    if is_refused(error) {
        return Failure::lasting(PRIVATE);
    }
    let message = if error.is_timeout() {
        "The other side did not answer in time."
    } else if error.is_connect() {
        "There is no connection to the address."
    } else {
        "The connection broke."
    };
    Failure {
        may_have_arrived: !error.is_connect(),
        ..Failure::temporary(message)
    }
}

fn retry_after(value: &HeaderValue) -> Option<Duration> {
    let text = value.to_str().ok()?.trim();
    let seconds = match text.parse::<f64>() {
        Ok(seconds) => seconds,
        Err(_) => {
            let until: DateTime<Utc> = DateTime::parse_from_rfc2822(text).ok()?.to_utc();
            (until - Utc::now()).num_seconds() as f64
        }
    };
    Some(Duration::from_secs_f64(seconds.clamp(0.0, 6.0 * 3600.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn private_addresses_are_not_called() {
        let config = crate::testing::context().config;
        let trap = crate::testing::Trap::new().await;
        for url in trap.urls() {
            let message = Message::Http(Request::json(url.clone(), &serde_json::json!({})));
            let outcome = sender().send(&config, &message).await;
            assert_eq!(outcome, Failure::lasting(PRIVATE).into(), "{url}");
        }
        assert_eq!(trap.connections(), 0);
        let mut open = (*config).clone();
        open.private_hosts = "127.0.0.0/8".parse().unwrap();
        let url = format!("http://127.0.0.1:{}/", trap.port());
        let message = Message::Http(Request::json(url, &serde_json::json!({})));
        assert_eq!(sender().send(&open, &message).await.status_code, Some(200));
        assert_eq!(sender().send(&config, &message).await.status_code, None);
    }
}
