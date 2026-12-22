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
}
