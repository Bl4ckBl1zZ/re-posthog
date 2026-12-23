//! The pass for a shared link that has a password. Whoever gives the password gets it, and
//! sends it with each request for what the link shows.

use axum::http::{HeaderMap, header};
use chrono::Utc;

use crate::secrets::Secrets;

/// How long somebody can look after giving the password.
const OPEN_HOURS: i64 = 24;

fn purpose(token: &str) -> String {
    format!("share:{token}")
}

/// For somebody who has given the password with this id.
pub fn pass(secrets: &Secrets, token: &str, password: i64) -> String {
    let until = Utc::now().timestamp() + OPEN_HOURS * 3600;
    secrets.seal_text(&purpose(token), &format!("{password}:{until}"))
}

/// Whether the caller may see it: the link needs no password, or they have given one of
/// `passwords`. A pass works until its password is deleted, or its time is over. A link that
/// needs a password and has none is open to nobody.
pub fn is_open(
    secrets: &Secrets,
    token: &str,
    needs_password: bool,
    passwords: &[i64],
    headers: &HeaderMap,
) -> bool {
    if !needs_password {
        return true;
    }
    let pass = headers.get(header::AUTHORIZATION);
    let pass = pass.and_then(|pass| pass.to_str().ok()?.strip_prefix("Bearer "));
    let pass = pass.and_then(|pass| secrets.open_text(&purpose(token), pass).ok());
    let pass = pass.as_deref().and_then(|pass| pass.split_once(':'));
    pass.is_some_and(|(password, until)| {
        password.parse().is_ok_and(|id| passwords.contains(&id))
            && until
                .parse()
                .is_ok_and(|until: i64| until > Utc::now().timestamp())
    })
}
