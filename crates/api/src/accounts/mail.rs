//! E-mail. Without a mail server the API returns links to an admin instead.

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use lettre::message::Mailbox;
use lettre::{AsyncSmtpTransport, AsyncTransport as _, Message, Tokio1Executor};

#[derive(Debug, Clone)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
#[error("cannot send mail: {0}")]
pub struct MailError(String);

#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send(&self, mail: Mail) -> Result<(), MailError>;
}

/// Keeps mails in memory and logs only that there was one. For tests.
#[derive(Default)]
pub struct LogMailer(pub Mutex<Vec<Mail>>);

#[async_trait]
impl Mailer for LogMailer {
    async fn send(&self, mail: Mail) -> Result<(), MailError> {
        tracing::info!("mail not sent: there is no mail server");
        let mut mails = self.0.lock().map_err(|e| MailError(e.to_string()))?;
        mails.push(mail);
        Ok(())
    }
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
            .map_err(|_| MailError("the address of the mail server is not valid".into()))?;
        let from = from.parse();
        Ok(Self {
            transport: transport.timeout(Some(Duration::from_secs(15))).build(),
            from: from.map_err(|_| MailError("the sender is not valid".into()))?,
        })
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, mail: Mail) -> Result<(), MailError> {
        let to = mail.to.parse();
        let to = to.map_err(|_| MailError("the recipient is not valid".into()))?;
        let message = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, to))
            .subject(mail.subject)
            .body(mail.text)
            .map_err(|error| MailError(error.to_string()))?;
        let sent = self.transport.send(message).await;
        // Servers repeat the recipient in their answer, so only the kind is kept.
        sent.map(|_| ()).map_err(|error| {
            let kind = if error.is_permanent() {
                "the server refused the message"
            } else if error.is_timeout() {
                "the server did not answer in time"
            } else {
                "the connection to the server failed"
            };
            MailError(kind.into())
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
}
