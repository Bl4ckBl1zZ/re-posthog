//! E-mail. Without a mail server the API returns links to an admin instead.

use std::time::Duration;

use async_trait::async_trait;
use lettre::message::{Mailbox, MultiPart};
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Message, Tokio1Executor};

#[derive(Debug, Clone)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
    /// The same for mail programs that show HTML.
    pub html: Option<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot send mail: {reason}")]
pub struct MailError {
    reason: String,
    pub fate: Fate,
}

/// What became of a mail that was not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// It cannot be sent. Trying again does not help.
    Refused,
    /// It did not arrive, and can be sent again.
    NotSent,
    /// It may have arrived. Sending it again could make two.
    Unknown,
}

fn refused(reason: impl Into<String>) -> MailError {
    MailError {
        reason: reason.into(),
        fate: Fate::Refused,
    }
}

#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send(&self, mail: Mail) -> Result<(), MailError>;
}

pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    /// `smtps://user:password@host:465`, or `smtp://user:password@host:587?tls=required`
    /// for STARTTLS. `from` is an address, or `Name <address>`.
    pub fn new(url: &str, from: &str) -> Result<Self, MailError> {
        // The parser's message may repeat the address, which holds a password.
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
            .map_err(|_| refused("the address of the mail server is not valid"))?;
        let from = from.parse();
        Ok(Self {
            transport: transport.timeout(Some(Duration::from_secs(15))).build(),
            from: from.map_err(|_| refused("the sender is not valid"))?,
        })
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, mail: Mail) -> Result<(), MailError> {
        let to = mail.to.parse();
        let to = to.map_err(|_| refused("the recipient is not valid"))?;
        let message = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, to))
            .subject(mail.subject);
        let message = match mail.html {
            None => message.body(mail.text),
            Some(html) => message.multipart(MultiPart::alternative_plain_html(mail.text, html)),
        };
        let message = message.map_err(|error| refused(error.to_string()))?;
        let sent = self.transport.send(message).await;
        // Servers repeat the recipient in their answer, so only the kind is kept.
        sent.map(|_| ()).map_err(|error| {
            // The library tells a connection that never came about from one that was lost
            // in the middle only in its text.
            let is_unconnected = error.to_string().starts_with("Connection error");
            let (reason, fate) = if error.is_permanent() {
                ("the server refused the message", Fate::Refused)
            } else if error.is_transient() || error.is_tls() || is_unconnected {
                ("the server cannot be used now", Fate::NotSent)
            } else if error.is_timeout() {
                ("the server did not answer in time", Fate::Unknown)
            } else {
                ("the connection to the server failed", Fate::Unknown)
            };
            MailError {
                reason: reason.into(),
                fate,
            }
        })
    }
}

pub fn is_address(text: &str) -> bool {
    text.len() <= 254 && text.parse::<lettre::Address>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_checked() {
        assert!(is_address("a.b+c@example.com"));
        for text in [
            "",
            "a",
            "a@",
            "@b",
            "a b@c.de",
            "a@b.de\r\nBcc: x@y.z",
            "a@b.de,c@d.ef",
        ] {
            assert!(!is_address(text), "{text}");
        }
    }

    #[test]
    fn a_bad_server_address_is_not_repeated() {
        let error = SmtpMailer::new("http://user:hunter2@host", "a@b.de");
        assert!(!error.err().unwrap().to_string().contains("hunter2"));
    }

    /// Plays a mail server for one message and returns what the client sent.
    async fn serve(listener: tokio::net::TcpListener, answer: &'static str) -> String {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        let mut received = String::new();
        let mut in_message = false;
        write.write_all(b"220 test\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            received += &line;
            received.push('\n');
            let reply = match line.as_str() {
                "." => {
                    in_message = false;
                    answer
                }
                _ if in_message => continue,
                "DATA" => {
                    in_message = true;
                    "354 go on"
                }
                "QUIT" => "221 bye",
                _ => "250 ok",
            };
            let reply = format!("{reply}\r\n");
            write.write_all(reply.as_bytes()).await.unwrap();
        }
        received
    }

    #[tokio::test]
    async fn mails_are_sent_over_smtp() {
        for (answer, works) in [("250 ok", true), ("550 no me@example.com here", false)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("smtp://{}", listener.local_addr().unwrap());
            let mailer = SmtpMailer::new(&url, "Analytics <from@example.com>").unwrap();
            let server = tokio::spawn(serve(listener, answer));
            let mail = Mail {
                to: "me@example.com".into(),
                subject: "Invitation to A\r\nBcc: x@example.com".into(),
                text: "The link".into(),
                html: None,
            };
            let sent = mailer.send(mail).await;
            assert_eq!(sent.is_ok(), works);
            if let Err(error) = sent {
                assert!(!error.to_string().contains("example.com"), "{error}");
            }
            drop(mailer);
            let received = server.await.unwrap();
            assert!(received.contains("RCPT TO:<me@example.com>"));
            assert!(received.contains("The link"));
            assert!(!received.contains("\nBcc:"), "{received}");
        }
    }

    #[tokio::test]
    async fn what_surely_did_not_arrive_is_known() {
        let mail = Mail {
            to: "me@example.com".into(),
            subject: "A".into(),
            text: "B".into(),
            html: None,
        };
        for (answer, fate) in [
            (None, Fate::NotSent),
            (Some("451 later"), Fate::NotSent),
            (Some("550 never"), Fate::Refused),
            (Some(""), Fate::Unknown),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("smtp://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                match answer {
                    None => drop(listener),
                    // Hangs up in the middle of the conversation.
                    Some("") => {
                        use tokio::io::AsyncWriteExt as _;
                        let (mut stream, _) = listener.accept().await.unwrap();
                        stream.write_all(b"220 test\r\n").await.unwrap();
                    }
                    Some(answer) => drop(serve(listener, answer).await),
                }
            });
            if answer.is_none() {
                tokio::task::yield_now().await;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let mailer = SmtpMailer::new(&url, "from@example.com").unwrap();
            let error = mailer.send(mail.clone()).await.unwrap_err();
            assert_eq!(error.fate, fate, "{answer:?} {error}");
            drop(mailer);
            server.await.unwrap();
        }
    }
}
