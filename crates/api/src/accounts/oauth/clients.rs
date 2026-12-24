//! Who asks to be connected: clients with a document about themselves at an address of theirs
//! (Client ID Metadata Documents), and those that register, which are older.
//!
//! Anyone can write anything in either. All that is known for sure is where the answer is
//! sent, so that is what the person is shown.

use std::time::Duration;

use app_core::error::ApiError;
use app_core::network::{Network, Redirects};
use axum::Json;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use reqwest::Url;
use serde::Deserialize;
use serde_json::json;

use super::super::Accounts;
use super::super::crypto::random_token;
use super::super::http::{Client as Address, Service};
use super::{Refused, read};

const PREFIX: &str = "app_";
const MAX_URIS: usize = 10;
const MAX_URI: usize = 2000;
const MAX_NAME: usize = 100;
/// Of all addresses of one client that registers.
const MAX_ALL_URIS: usize = 4000;
/// Clients that registered and that nobody has connected yet. Strangers can make them, from as
/// many addresses as they have. Whoever loses theirs registers again.
const MAX_WAITING: i64 = 5000;
/// Of a document, which is about half of one kB.
const MAX_DOCUMENT: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

/// Programs on a computer that take an answer with a scheme of their own. Others need a dot in
/// theirs, as `com.example.app`, which is what the standard asks for. Without this list a
/// client could have any program of the system opened.
const APP_SCHEMES: [&str; 12] = [
    "claude",
    "codex",
    "cursor",
    "goose",
    "jetbrains",
    "kiro",
    "raycast",
    "vscode",
    "vscode-insiders",
    "warp",
    "windsurf",
    "zed",
];

#[derive(Debug, sqlx::FromRow)]
pub struct Client {
    pub id: String,
    pub name: String,
    pub uri: Option<String>,
    pub redirect_uris: Vec<String>,
    pub is_document: bool,
}

/// What an address of an answer leads to.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Website,
    /// A program that listens on the computer of the person.
    Computer,
    /// One that has a scheme of its own.
    App,
}

pub fn target(url: &Url) -> Target {
    match url.scheme() {
        "https" | "http" if is_loopback(url) => Target::Computer,
        "https" | "http" => Target::Website,
        _ => Target::App,
    }
}

fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// An address that an answer may be sent to.
fn redirect(text: &str) -> Result<Url, &'static str> {
    if text.len() > MAX_URI {
        return Err("A redirect address is too long.");
    }
    let url: Url = text
        .parse()
        .map_err(|_| "A redirect address is not valid.")?;
    if url.fragment().is_some() {
        return Err("A redirect address must not have a fragment.");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("A redirect address must not have a user name.");
    }
    let scheme = url.scheme();
    let is_fine = match scheme {
        "https" => true,
        "http" => is_loopback(&url),
        _ => APP_SCHEMES.contains(&scheme) || scheme.contains('.'),
    };
    if !is_fine {
        return Err(
            "A redirect address starts with https://, with http://localhost or http://127.0.0.1, \
             or with the scheme of an app, such as com.example.app:/.",
        );
    }
    Ok(url)
}

/// Exactly the same. Only programs on the computer of the person may have another port each
/// time, since they take one that is free (RFC 8252).
fn fits(registered: &Url, asked: &Url) -> bool {
    if registered == asked {
        return true;
    }
    if registered.scheme() != "http" || !is_loopback(registered) || !is_loopback(asked) {
        return false;
    }
    let mut same = asked.clone();
    same.set_port(registered.port()).is_ok() && same == *registered
}

impl Client {
    /// The address that the answer goes to, if the client has it. It may leave it out if it
    /// has only one.
    pub fn redirect(&self, asked: Option<&str>) -> Option<Url> {
        let known = self.redirect_uris.iter();
        let mut known = known.filter_map(|uri| redirect(uri).ok());
        match asked {
            Some(asked) => {
                let asked = redirect(asked).ok()?;
                known.any(|known| fits(&known, &asked)).then_some(asked)
            }
            None if self.redirect_uris.len() == 1 => known.next(),
            None => None,
        }
    }

    /// The site that answers for the name, if there is one.
    pub fn host(&self) -> Option<String> {
        let url: Url = self.id.parse().ok().filter(|_| self.is_document)?;
        url.host_str().map(str::to_owned)
    }
}

/// Names come from strangers. Without what can turn or hide the text after it.
fn clean(name: &str) -> String {
    let is_shown = |letter: &char| {
        !letter.is_control()
            && !matches!(*letter, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{feff}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
    };
    let name: String = name.chars().filter(is_shown).take(MAX_NAME).collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only a page of the web is shown as a link.
fn website(uri: Option<&str>) -> Option<String> {
    let url: Url = uri?.parse().ok()?;
    let is_fine = url.scheme() == "https" && url.as_str().len() <= MAX_URI;
    is_fine.then(|| url.into())
}

/// Whether an id is the address of a document. The spelling must be the usual one, so that
/// one document has one id.
fn is_document(id: &str) -> bool {
    let Ok(url) = id.parse::<Url>() else {
        return false;
    };
    url.scheme() == "https"
        && url.as_str() == id
        && id.len() <= MAX_URI
        && url.path() != "/"
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

#[derive(Deserialize)]
struct Document {
    client_id: String,
    client_name: Option<String>,
    client_uri: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

/// A client from its document. Addresses of kinds that are not allowed are left out.
fn from_document(id: &str, text: &[u8]) -> Result<Client, &'static str> {
    let document: Document = serde_json::from_slice(text)
        .map_err(|_| "The document of the app is not JSON with what is needed.")?;
    if document.client_id != id {
        return Err("The document of the app is about another address.");
    }
    let uris = document.redirect_uris.iter().take(MAX_URIS * 2);
    let uris = uris.filter_map(|uri| redirect(uri).ok()).map(String::from);
    let mut client = Client {
        id: id.to_owned(),
        name: clean(document.client_name.as_deref().unwrap_or_default()),
        uri: website(document.client_uri.as_deref()),
        redirect_uris: uris.collect(),
        is_document: true,
    };
    if client.redirect_uris.is_empty() {
        return Err("The document of the app has no redirect address that can be used.");
    }
    if client.name.is_empty() {
        client.name = client.host().unwrap_or_default();
    }
    Ok(client)
}

impl Accounts {
    /// Only for someone who is signed in: strangers must not have this server ask addresses.
    pub async fn oauth_client(&self, user: i64, id: &str) -> Result<Client, ApiError> {
        let unknown = || {
            let detail = "This app is not known here. Remove the connection in the app and add it \
                again.";
            ApiError::invalid("client_id", detail)
        };
        let is_document = is_document(id);
        if !is_document && !id.starts_with(PREFIX) || id.contains('\0') {
            return Err(unknown());
        }
        let known: Option<Client> = sqlx::query_as(
            "SELECT id, name, uri, redirect_uris, is_document FROM oauth_clients
             WHERE id = $1 AND (NOT is_document OR checked_at > now() - interval '1 day')",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        match known {
            Some(client) => Ok(client),
            None if !is_document => Err(unknown()),
            None => {
                self.limits.documents.check(user)?;
                let text = Self::fetch_document(id).await;
                let client = text.and_then(|text| from_document(id, &text));
                let client = client.map_err(|detail| ApiError::invalid("client_id", detail))?;
                sqlx::query(
                    "INSERT INTO oauth_clients (id, name, uri, redirect_uris, is_document)
                     VALUES ($1, $2, $3, $4, true)
                     ON CONFLICT (id) DO UPDATE SET name = $2, uri = $3, redirect_uris = $4,
                         checked_at = now()",
                )
                .bind(&client.id)
                .bind(&client.name)
                .bind(&client.uri)
                .bind(&client.redirect_uris)
                .execute(&self.pool)
                .await?;
                Ok(client)
            }
        }
    }

    /// No redirects, not long and not much. No private addresses either, also not those that
    /// the operator allows for webhooks: anyone can write the address of a document.
    async fn fetch_document(id: &str) -> Result<Vec<u8>, &'static str> {
        let failed = "The document of the app could not be read.";
        let client = Network::default().client(TIMEOUT, Redirects::Refused);
        let client = client.map_err(|_| failed)?;
        let (client, url) = client.to(id).map_err(|_| failed)?;
        let request = client.get(url).header(header::ACCEPT, "application/json");
        let mut answer = request.send().await.map_err(|_| failed)?;
        let kind = answer.headers().get(header::CONTENT_TYPE);
        let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        if answer.status() != StatusCode::OK || !kind.to_ascii_lowercase().contains("json") {
            return Err(failed);
        }
        let mut text = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(|_| failed)? {
            text.extend_from_slice(&part);
            if text.len() > MAX_DOCUMENT {
                return Err("The document of the app is too large.");
            }
        }
        Ok(text)
    }
}

#[derive(Deserialize)]
pub struct Registration {
    client_name: Option<String>,
    client_uri: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

/// Anyone can register, so it gives nothing: a person still has to allow the app something.
pub async fn register(
    Service(accounts): Service,
    Address(address): Address,
    request: Request,
) -> Result<Response, Refused> {
    accounts.limits.registrations.check(address)?;
    let input: Registration = read(request).await.map_err(|error| Refused {
        error: "invalid_client_metadata",
        ..error
    })?;
    let wrong = |detail| Refused::new("invalid_redirect_uri", detail);
    if input.redirect_uris.is_empty() || input.redirect_uris.len() > MAX_URIS {
        return Err(wrong("Give 1 to 10 redirect_uris."));
    }
    if input.redirect_uris.iter().map(String::len).sum::<usize>() > MAX_ALL_URIS {
        return Err(wrong("The redirect_uris are too long."));
    }
    let uris = input.redirect_uris.iter().map(|uri| redirect(uri));
    let uris: Result<Vec<_>, _> = uris.map(|url| url.map(String::from)).collect();
    let uris = uris.map_err(wrong)?;
    let mut name = clean(input.client_name.as_deref().unwrap_or_default());
    if name.is_empty() {
        name = "An app without a name".into();
    }
    let uri = website(input.client_uri.as_deref());
    let id = random_token(PREFIX);
    sqlx::query(
        "INSERT INTO oauth_clients (id, name, uri, redirect_uris, is_document)
         VALUES ($1, $2, $3, $4, false)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&uri)
    .bind(uris)
    .execute(&accounts.pool)
    .await?;
    // `used_at` twice: someone may connect one at this moment.
    sqlx::query(
        "DELETE FROM oauth_clients WHERE used_at IS NULL AND id IN (
             SELECT id FROM oauth_clients WHERE used_at IS NULL AND NOT is_document
             ORDER BY created_at DESC OFFSET $1)",
    )
    .bind(MAX_WAITING)
    .execute(&accounts.pool)
    .await?;
    let mut body = json!({
        "client_id": id,
        "client_id_issued_at": Utc::now().timestamp(),
        "client_name": name,
        "redirect_uris": input.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        // Also if it asked for a secret: there are none here.
        "token_endpoint_auth_method": "none",
    });
    if let Some(uri) = uri {
        body["client_uri"] = uri.into();
    }
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(uris: &[&str]) -> Client {
        Client {
            id: "app_x".into(),
            name: "x".into(),
            uri: None,
            redirect_uris: uris.iter().map(|uri| (*uri).to_owned()).collect(),
            is_document: false,
        }
    }

    #[test]
    fn only_safe_redirect_addresses() {
        for fine in [
            "https://claude.ai/api/mcp/auth_callback",
            "http://localhost:3118/callback",
            "http://127.0.0.1/callback",
            "http://[::1]:5/callback",
            "cursor://anysphere.cursor-mcp/oauth/callback",
            "com.example.app:/oauth",
        ] {
            assert!(redirect(fine).is_ok(), "{fine}");
        }
        for wrong in [
            "http://claude.ai/callback",
            "http://localhost.evil.example/callback",
            "http://127.0.0.1.evil.example/",
            "https://claude.ai/callback#part",
            "https://claude.ai@evil.example/callback",
            "javascript:alert(1)",
            "JavaScript://a.example/%0aalert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "ms-msdt:/id",
            "search-ms:query=x",
            "callback",
            "",
        ] {
            assert!(redirect(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn redirect_addresses_must_be_the_same() {
        let web = client(&["https://a.example/callback"]);
        assert!(web.redirect(Some("https://a.example/callback")).is_some());
        assert!(web.redirect(None).is_some());
        for wrong in [
            "https://a.example/callback/",
            "https://a.example/callback?a=b",
            "https://a.example/callback/../x",
            "https://a.example:8443/callback",
            "https://b.a.example/callback",
            "http://a.example/callback",
        ] {
            assert!(web.redirect(Some(wrong)).is_none(), "{wrong}");
        }
        let local = client(&["http://127.0.0.1/callback", "http://localhost:1/callback"]);
        assert!(local.redirect(None).is_none());
        for fine in [
            "http://127.0.0.1:5123/callback",
            "http://localhost:9/callback",
        ] {
            assert!(local.redirect(Some(fine)).is_some(), "{fine}");
        }
        for wrong in ["http://127.0.0.1:5/other", "http://[::1]:5/callback"] {
            assert!(local.redirect(Some(wrong)).is_none(), "{wrong}");
        }
    }

    #[test]
    fn reads_documents() {
        let id = "https://app.example/oauth/client.json";
        assert!(is_document(id));
        for wrong in [
            "http://app.example/client.json",
            "https://app.example",
            "https://app.example/",
            "https://app.example/a/../client.json",
            "https://APP.example/client.json",
            "https://user@app.example/client.json",
            "https://app.example/client.json#a",
            "app_x",
        ] {
            assert!(!is_document(wrong), "{wrong}");
        }
        let text = |id: &str, uris: &[&str]| {
            let name = "Cla\u{202e}ude\n x";
            json!({"client_id": id, "client_name": name, "redirect_uris": uris,
                "client_uri": "javascript:alert(1)"})
            .to_string()
        };
        let uris = ["https://app.example/back", "javascript:alert(1)"];
        let found = from_document(id, text(id, &uris).as_bytes());
        let found = found.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(found.name, "Claude x");
        assert_eq!(found.redirect_uris, ["https://app.example/back"]);
        assert_eq!(found.uri, None);
        assert_eq!(found.host().as_deref(), Some("app.example"));
        let other = text("https://other.example/client.json", &uris);
        assert!(from_document(id, other.as_bytes()).is_err());
        assert!(from_document(id, text(id, &["javascript:alert(1)"]).as_bytes()).is_err());
        assert!(from_document(id, b"<html>").is_err());
    }

    #[test]
    fn says_where_an_answer_goes() {
        let kind = |text: &str| redirect(text).map(|url| target(&url));
        assert_eq!(kind("https://a.example/b"), Ok(Target::Website));
        assert_eq!(kind("http://localhost:5/b"), Ok(Target::Computer));
        assert_eq!(kind("cursor://a/b"), Ok(Target::App));
    }
}
