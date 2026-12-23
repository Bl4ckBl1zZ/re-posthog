//! Requests to addresses that users typed in. Private ones are refused, also when a
//! name points to one, unless `ALLOW_PRIVATE_NETWORK` is set.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, RETRY_AFTER, USER_AGENT};

use crate::config::Config;
use crate::error::ApiError;
use crate::mail::{Fate, Mail, Mailer, SmtpMailer};

const TIMEOUT: Duration = Duration::from_secs(15);
/// Of the answer, to show it.
const KEPT: usize = 1000;
pub const PRIVATE: &str = "The address is in a private network, which this server does not call.";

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

/// Whether an address belongs to somebody on the internet.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19))
        // Multicast, reserved and broadcast.
        || a >= 224)
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let parts = address.segments();
    let embedded = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        is_public_v4(Ipv4Addr::new(a, b, c, d))
    };
    match parts {
        // An address of version 4 in another form.
        [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
            embedded(high, low)
        }
        [0x2002, high, low, ..] => embedded(high, low),
        // Tunnels and other special uses, and documentation.
        [0x2001, second, ..] if second < 0x200 || second == 0xdb8 => false,
        [0x3fff, second, ..] if second < 0x1000 => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// Leaves out private addresses, at the moment of the connection: a check before that
/// could see another answer.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|it| is_public(it.ip())).collect();
            match public.is_empty() {
                true => Err(PRIVATE.into()),
                false => Ok(Box::new(public.into_iter()) as Addrs),
            }
        })
    }
}

/// Without redirects, since they can lead anywhere, and without a proxy, which would
/// look up names itself.
pub fn client(allow_private: bool, timeout: Duration) -> reqwest::Result<reqwest::Client> {
    let builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .pool_idle_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy();
    match allow_private {
        true => builder,
        false => builder.dns_resolver(Arc::new(PublicOnly)),
    }
    .build()
}

/// Checks the form of an address, and refuses it if it is written as a private one.
/// Names are checked when they are looked up.
pub fn check_url(url: &str, allow_private: bool) -> Result<Url, String> {
    let url: Url = url
        .trim()
        .parse()
        .map_err(|_| "The address is not valid. It starts with https://.".to_owned())?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err("The address must start with https:// or http://.".into());
    }
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_start_matches('[').trim_end_matches(']').parse();
    let is_private = ip.is_ok_and(|ip: IpAddr| !is_public(ip));
    if is_private && !allow_private {
        return Err(PRIVATE.into());
    }
    Ok(url)
}

pub struct Sender {
    public: reqwest::Client,
    any: reqwest::Client,
    mailer: tokio::sync::OnceCell<Option<SmtpMailer>>,
}

/// One for the process, so that connections are used again.
pub fn sender() -> Result<&'static Sender, ApiError> {
    static SENDER: LazyLock<Result<Sender, String>> = LazyLock::new(|| {
        let client = |any| client(any, TIMEOUT).map_err(|error| error.to_string());
        Ok(Sender {
            public: client(false)?,
            any: client(true)?,
            mailer: tokio::sync::OnceCell::new(),
        })
    });
    SENDER
        .as_ref()
        .map_err(|error| ApiError::internal(error.as_str()))
}

impl Sender {
    pub async fn send(&self, config: &Config, message: &Message) -> Outcome {
        match message {
            Message::Http(request) => self.http(config, request).await,
            Message::Mail(mail) => self.mail(config, mail).await,
        }
    }

    async fn http(&self, config: &Config, request: &Request) -> Outcome {
        match self.try_http(config, request).await {
            Ok(outcome) => outcome,
            Err(failure) => failure.into(),
        }
    }

    async fn try_http(&self, config: &Config, request: &Request) -> Result<Outcome, Failure> {
        let allow = config.allow_private_network;
        let url = check_url(&request.url, allow).map_err(Failure::lasting)?;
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
        let client = if allow { &self.any } else { &self.public };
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
    let mut source: Option<&dyn std::error::Error> = Some(error);
    while let Some(cause) = source {
        if cause.to_string() == PRIVATE {
            return Failure::lasting(PRIVATE);
        }
        source = cause.source();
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

    #[test]
    fn private_addresses_are_known_in_all_forms() {
        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "192.0.0.8",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "2001::1",
            "2001:db8::1",
            "::7f00:1",
            "fec0::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "1.1.1.1",
            "172.32.0.1",
            "2606:4700::1111",
            "2a00:1450::1",
            "64:ff9b::101:101",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn addresses_are_checked_when_saving() {
        for url in [
            "http://127.0.0.1/",
            "http://[::1]:80/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://169.254.169.254/latest",
            "ftp://a.example/",
            "a.example",
            "",
        ] {
            assert!(check_url(url, false).is_err(), "{url}");
        }
        assert!(check_url("https://hooks.example.com/x", false).is_ok());
        assert!(check_url("http://127.0.0.1:9000/", true).is_ok());
    }

    #[tokio::test]
    async fn a_name_that_points_to_a_private_address_is_refused() {
        let client = client(false, TIMEOUT).unwrap();
        let error = client.get("http://localhost:1/").send().await.unwrap_err();
        assert_eq!(describe(&error), Failure::lasting(PRIVATE));
    }
}
