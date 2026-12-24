//! What the versions of the protocol ask of a message and of its answer. Nothing is kept
//! between two messages, in no version.
//!
//! From 2026-07-28 on each message says its version and what the client can do. Before, a
//! client said it once, with `initialize`. Such clients send the version in a header, or
//! nothing at all, so their messages are recognised by what is missing.

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

/// Each message stands for itself.
pub(super) const MODERN: &str = "2026-07-28";
/// They begin with `initialize`. The newest first.
pub(super) const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER: &str = "io.modelcontextprotocol/serverInfo";

pub(super) const NOT_JSON: i32 = -32700;
pub(super) const NOT_A_REQUEST: i32 = -32600;
pub(super) const NO_METHOD: i32 = -32601;
pub(super) const WRONG_PARAMETERS: i32 = -32602;
const HEADERS_DIFFER: i32 = -32020;
const NO_SUCH_VERSION: i32 = -32022;
/// Only of versions before 2026-07-28.
const NO_RESOURCE: i32 = -32002;

/// How long a client can keep a list, in ms. Rights of a key can change at any time, and
/// each call checks them again.
const FRESH: u32 = 5 * 60 * 1000;

/// What a message says about its client.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Client {
    pub is_modern: bool,
    /// Whether it can ask its user a question with a form.
    pub asks_user: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct Refused {
    code: i32,
    text: String,
    data: Option<Value>,
}

impl Refused {
    fn new(code: i32, text: impl Into<String>) -> Self {
        let (text, data) = (text.into(), None);
        Self { code, text, data }
    }

    pub fn answer(self, id: &Value) -> Response {
        let mut error = json!({"code": self.code, "message": self.text});
        if let Some(data) = self.data {
            error["data"] = data;
        }
        let body = json!({"jsonrpc": "2.0", "id": id, "error": error});
        (StatusCode::BAD_REQUEST, Json(body)).into_response()
    }
}

/// Which version a message belongs to. `Err`: its parts do not fit together.
pub(super) fn client(headers: &HeaderMap, message: &Value) -> Result<Client, Refused> {
    let method = message["method"].as_str().unwrap_or_default();
    let parameters = &message["params"];
    let in_header = match headers.get("mcp-protocol-version") {
        Some(value) => Some(value.to_str().unwrap_or("?").trim()),
        None => None,
    };
    let in_body = parameters["_meta"][VERSION].as_str();
    let is_old = |version: &str| LEGACY.contains(&version);
    if method == "initialize" || (in_body.is_none_or(is_old) && in_header.is_none_or(is_old)) {
        // `server/discover` came with the versions that have these fields.
        if method != "server/discover" {
            let (is_modern, asks_user) = (false, false);
            return Ok(Client {
                is_modern,
                asks_user,
            });
        }
    }
    let Some(version) = in_body else {
        let text = format!("params._meta needs {VERSION}.");
        return Err(Refused::new(WRONG_PARAMETERS, text));
    };
    let Some(capabilities) = parameters["_meta"][CAPABILITIES].as_object() else {
        let text = format!("params._meta needs {CAPABILITIES}.");
        return Err(Refused::new(WRONG_PARAMETERS, text));
    };
    same("MCP-Protocol-Version", in_header, version)?;
    if version != MODERN {
        let mut supported = vec![MODERN];
        supported.extend(LEGACY);
        return Err(Refused {
            code: NO_SUCH_VERSION,
            text: "Unsupported protocol version".into(),
            data: Some(json!({"supported": supported, "requested": version})),
        });
    }
    let header = |name: &str| headers.get(name).map(|value| value.to_str().unwrap_or("?"));
    same("Mcp-Method", header("mcp-method"), method)?;
    let name = match method {
        "tools/call" | "prompts/get" => Some(&parameters["name"]),
        "resources/read" => Some(&parameters["uri"]),
        _ => None,
    };
    if let Some(name) = name {
        let sent = header("mcp-name").map(|value| match in_base64(value) {
            Some(text) => text,
            None => value.to_owned(),
        });
        same(
            "Mcp-Name",
            sent.as_deref(),
            name.as_str().unwrap_or_default(),
        )?;
    }
    let asks_user = capabilities.get("elicitation").is_some_and(|modes| {
        // Without a mode it is the form, as before there were others.
        modes.is_object() && (!modes["form"].is_null() || modes["url"].is_null())
    });
    let is_modern = true;
    Ok(Client {
        is_modern,
        asks_user,
    })
}

/// Something in between may have decided by the header, so it must say what the body says.
fn same(name: &str, header: Option<&str>, body: &str) -> Result<(), Refused> {
    match header {
        Some(value) if value == body => Ok(()),
        Some(_) => {
            let text = format!("Header mismatch: {name} differs from the message");
            Err(Refused::new(HEADERS_DIFFER, text))
        }
        None => {
            let text = format!("Header mismatch: {name} is missing");
            Err(Refused::new(HEADERS_DIFFER, text))
        }
    }
}

/// The text in `=?base64?…?=`, for names that a header cannot hold as they are.
fn in_base64(value: &str) -> Option<String> {
    let text = value.strip_prefix("=?base64?")?.strip_suffix("?=")?;
    let (mut out, mut bits, mut count) = (Vec::new(), 0u32, 0);
    for letter in text.trim_end_matches('=').bytes() {
        let six = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6 | u32::from(six)) & 0xffff;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count & 0xff) as u8);
        }
    }
    String::from_utf8(out).ok()
}

pub(super) fn server() -> Value {
    json!({"name": "analytics", "title": "Analytics", "version": env!("CARGO_PKG_VERSION")})
}

impl Client {
    /// The answer to a message.
    pub fn result(self, id: &Value, mut result: Value) -> Value {
        if self.is_modern {
            if let Some(result) = result.as_object_mut() {
                let kind = result.entry("resultType");
                kind.or_insert_with(|| "complete".into());
                let about = result.entry("_meta").or_insert_with(|| Map::new().into());
                about[SERVER] = server();
            }
        }
        json!({"jsonrpc": "2.0", "id": id, "result": result})
    }

    /// Of something that a client can keep. What it gets depends on its key, so nobody else
    /// may see its copy.
    pub fn kept(self, id: &Value, mut result: Value) -> Value {
        if self.is_modern {
            result["ttlMs"] = FRESH.into();
            result["cacheScope"] = "private".into();
        }
        self.result(id, result)
    }

    pub fn no_method(self, id: &Value) -> Response {
        let answer = failed(id, NO_METHOD, "Method not found");
        match self.is_modern {
            true => (StatusCode::NOT_FOUND, answer).into_response(),
            false => answer,
        }
    }

    pub fn no_resource(self, id: &Value) -> Response {
        let code = match self.is_modern {
            true => WRONG_PARAMETERS,
            false => NO_RESOURCE,
        };
        failed(id, code, "There is no such resource.")
    }
}

pub(super) fn failed(id: &Value, code: i32, text: &str) -> Response {
    let error = json!({"code": code, "message": text});
    Json(json!({"jsonrpc": "2.0", "id": id, "error": error})).into_response()
}

/// Where a client finds out how to sign in, and what for.
pub(super) struct Door {
    /// Address of this server, without a path.
    pub site: String,
}

impl Door {
    fn challenge(&self, more: &str, scopes: &str) -> [(header::HeaderName, HeaderValue); 1] {
        let site = &self.site;
        let text = format!(
            "Bearer resource_metadata=\"{site}/.well-known/oauth-protected-resource/mcp\", \
             scope=\"{scopes}\"{more}"
        );
        // Scopes are our own names, and the address was read as one at the start.
        let value = HeaderValue::from_str(&text);
        let value = value.unwrap_or_else(|_| HeaderValue::from_static("Bearer"));
        [(header::WWW_AUTHENTICATE, value)]
    }

    /// `had_key`: it is wrong, or does not count any more.
    pub fn sign_in(&self, scopes: &str, had_key: bool) -> Response {
        let more = match had_key {
            true => ", error=\"invalid_token\"",
            false => "",
        };
        let text = "Sign in with OAuth, or send a personal API key as Authorization: Bearer <key>.";
        let body = Json(json!({"error": text}));
        let head = self.challenge(more, scopes);
        (StatusCode::UNAUTHORIZED, head, body).into_response()
    }

    /// The client can ask its user for more, and then try again. `all`: also what it has, or
    /// it would lose that with the new token.
    pub fn needs_scope(&self, id: &Value, scope: &str, all: &str) -> Response {
        let more = ", error=\"insufficient_scope\"";
        let head = self.challenge(more, all);
        let text = format!("The connection has no scope {scope}.");
        (
            StatusCode::FORBIDDEN,
            head,
            failed(id, NOT_A_REQUEST, &text),
        )
            .into_response()
    }
}

/// Another website must not use a server that its visitor can reach, such as one in a
/// company. Programs send no `Origin`.
pub(super) fn is_foreign(headers: &HeaderMap, site: &str) -> bool {
    headers
        .get(header::ORIGIN)
        .is_some_and(|origin| !origin.as_bytes().eq_ignore_ascii_case(site.as_bytes()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn message(method: &str, version: Option<&str>, capabilities: Value) -> Value {
        let mut about = Map::new();
        if let Some(version) = version {
            about.insert(VERSION.into(), version.into());
            about.insert(CAPABILITIES.into(), capabilities);
        }
        json!({"jsonrpc": "2.0", "id": 1, "method": method,
            "params": {"name": "a", "_meta": about}})
    }

    fn headers(list: &[(&'static str, &str)]) -> HeaderMap {
        let pairs = list.iter();
        let pairs = pairs.map(|(name, value)| {
            let name = header::HeaderName::from_static(name);
            (name, HeaderValue::from_str(value).unwrap())
        });
        pairs.collect()
    }

    #[test]
    fn tells_old_from_new() {
        let old = message("tools/list", None, json!({}));
        assert!(!client(&headers(&[]), &old).unwrap().is_modern);
        for version in LEGACY {
            let head = headers(&[("mcp-protocol-version", version)]);
            assert!(!client(&head, &old).unwrap().is_modern, "{version}");
        }
        // Whoever greets is old, whatever else they say.
        let hello = message("initialize", Some(MODERN), json!({}));
        assert!(!client(&headers(&[]), &hello).unwrap().is_modern);
        let new = message("tools/list", Some(MODERN), json!({}));
        let head = [
            ("mcp-protocol-version", MODERN),
            ("mcp-method", "tools/list"),
        ];
        assert!(client(&headers(&head), &new).unwrap().is_modern);
    }

    #[test]
    fn headers_must_fit() {
        let new = message("tools/call", Some(MODERN), json!({}));
        let version = ("mcp-protocol-version", MODERN);
        let method = ("mcp-method", "tools/call");
        let code = |list: &[(&'static str, &str)], message: &Value| {
            client(&headers(list), message).map_err(|refused| refused.code)
        };
        assert!(code(&[version, method, ("mcp-name", "a")], &new).is_ok());
        let base64 = ("mcp-name", "=?base64?YQ==?=");
        assert!(code(&[version, method, base64], &new).is_ok());
        for list in [
            vec![],
            vec![version],
            vec![version, method],
            vec![version, method, ("mcp-name", "b")],
            vec![version, ("mcp-method", "tools/list"), ("mcp-name", "a")],
            vec![
                ("mcp-protocol-version", "2025-11-25"),
                method,
                ("mcp-name", "a"),
            ],
        ] {
            assert_eq!(code(&list, &new), Err(HEADERS_DIFFER), "{list:?}");
        }
        // The version only in the header is a message without its fields.
        let bare = message("tools/call", None, json!({}));
        assert_eq!(code(&[version, method], &bare), Err(WRONG_PARAMETERS));
        let bare = message("server/discover", None, json!({}));
        assert_eq!(code(&[], &bare), Err(WRONG_PARAMETERS));
        let odd = message("tools/list", Some("1900-01-01"), json!({}));
        let head = headers(&[("mcp-protocol-version", "1900-01-01")]);
        let refused = client(&head, &odd).unwrap_err();
        assert_eq!(refused.code, NO_SUCH_VERSION);
        let data = refused.data.unwrap();
        assert_eq!(data["supported"][0], MODERN);
        assert_eq!(data["requested"], "1900-01-01");
    }

    #[test]
    fn knows_who_can_ask() {
        let head = headers(&[
            ("mcp-protocol-version", MODERN),
            ("mcp-method", "tools/list"),
        ]);
        for (capabilities, expected) in [
            (json!({}), false),
            (json!({"elicitation": {}}), true),
            (json!({"elicitation": {"form": {}}}), true),
            (json!({"elicitation": {"form": {}, "url": {}}}), true),
            (json!({"elicitation": {"url": {}}}), false),
        ] {
            let message = message("tools/list", Some(MODERN), capabilities.clone());
            let client = client(&head, &message).unwrap();
            assert_eq!(client.asks_user, expected, "{capabilities}");
        }
    }

    #[test]
    fn reads_names_in_base64() {
        assert_eq!(
            in_base64("=?base64?SGVsbG8sIOS4lueVjA==?=").unwrap(),
            "Hello, 世界"
        );
        assert_eq!(in_base64("=?base64??=").unwrap(), "");
        assert_eq!(in_base64("plain"), None);
        assert_eq!(in_base64("=?base64?%?="), None);
    }

    #[test]
    fn other_websites_stay_out() {
        let site = "https://a.example";
        assert!(!is_foreign(&headers(&[]), site));
        assert!(!is_foreign(
            &headers(&[("origin", "https://A.example")]),
            site
        ));
        for origin in ["https://b.example", "null", "https://a.example.b", ""] {
            assert!(
                is_foreign(&headers(&[("origin", origin)]), site),
                "{origin}"
            );
        }
    }
}
