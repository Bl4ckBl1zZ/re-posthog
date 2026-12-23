//! The link at the end of a report, for people without an account. The page asks first,
//! because programs that check mails open all links in them.

use app_core::context::Context;
use app_core::error::ApiError;
use axum::extract::{Form, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse as _, Response};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::subscriptions::addresses;

const PURPOSE: &str = "unsubscribe";

#[derive(Serialize, Deserialize)]
struct Who {
    subscription: i64,
    address: String,
}

pub fn link(context: &Context, subscription: i64, address: &str) -> String {
    let address = address.to_owned();
    let who = Who {
        subscription,
        address,
    };
    let who = serde_json::to_string(&who).unwrap_or_default();
    // The letters of a sealed text need no escaping, except its colon, which is allowed.
    let token = context.secrets.seal_text(PURPOSE, &who);
    format!("{}/unsubscribe?token={token}", context.config.public_url)
}

#[derive(Deserialize)]
pub struct Token {
    #[serde(default)]
    token: String,
}

fn page(status: StatusCode, text: &str, form: &str) -> Response {
    let page = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Unsubscribe</title>\
         <meta name=\"viewport\" content=\"width=device-width\"></head>\
         <body style=\"font-family:sans-serif;max-width:30rem;margin:4rem auto;padding:0 1rem\">\
         <h1 style=\"font-size:1.25rem\">Unsubscribe</h1><p>{text}</p>{form}</body></html>"
    );
    (status, Html(page)).into_response()
}

fn read(context: &Context, token: &str) -> Option<Who> {
    let who = context.secrets.open_text(PURPOSE, token).ok()?;
    serde_json::from_str(&who).ok()
}

fn invalid() -> Response {
    page(StatusCode::NOT_FOUND, "This link does not work.", "")
}

pub async fn ask(State(context): State<Context>, Query(query): Query<Token>) -> Response {
    if read(&context, &query.token).is_none() {
        return invalid();
    }
    // It could be opened, so it only has harmless letters.
    let form = format!(
        "<form method=\"post\" action=\"/unsubscribe\">\
         <input type=\"hidden\" name=\"token\" value=\"{}\">\
         <button type=\"submit\">Unsubscribe</button></form>",
        query.token
    );
    page(
        StatusCode::OK,
        "Do you want to get no more of these reports?",
        &form,
    )
}

pub async fn confirm(State(context): State<Context>, Form(form): Form<Token>) -> Response {
    let Some(who) = read(&context, &form.token) else {
        return invalid();
    };
    match remove(&context, &who).await {
        Ok(()) => page(StatusCode::OK, "You will get no more of these reports.", ""),
        Err(error) => error.into_response(),
    }
}

/// The list without one address.
fn without(target: &str, address: &str) -> String {
    let rest = addresses(target).filter(|one| !one.eq_ignore_ascii_case(address));
    rest.collect::<Vec<_>>().join(",")
}

/// Takes the address of a deleted account out of all subscriptions, and out of what waits or
/// was sent. `among`: only in these organisations. Alerts go to accounts, so they need nothing.
pub async fn forget_address(
    db: &mut PgConnection,
    address: &str,
    among: Option<&[Uuid]>,
) -> sqlx::Result<()> {
    // First the subscriptions: a report that is being written holds the row of its own.
    let found: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, target_value FROM subscriptions
         WHERE target_type = 'email' AND strpos(lower(target_value), lower($1)) > 0
             AND team_id IN (SELECT t.id FROM teams t JOIN projects p ON p.id = t.project_id
                 WHERE $2::uuid[] IS NULL OR p.organization_id = ANY($2))
         ORDER BY id FOR UPDATE",
    )
    .bind(address)
    .bind(among)
    .fetch_all(&mut *db)
    .await?;
    for (id, target) in found {
        // Without anybody left, it is over.
        sqlx::query(
            "UPDATE subscriptions SET target_value = $2, deleted = deleted OR $2 = ''
             WHERE id = $1",
        )
        .bind(id)
        .bind(without(&target, address))
        .execute(&mut *db)
        .await?;
    }
    let found: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT d.id, d.target_value FROM subscription_deliveries d
         JOIN subscriptions s ON s.id = d.subscription_id
         JOIN teams t ON t.id = s.team_id JOIN projects p ON p.id = t.project_id
         WHERE d.target_type = 'email' AND strpos(lower(d.target_value), lower($1)) > 0
             AND ($2::uuid[] IS NULL OR p.organization_id = ANY($2))",
    )
    .bind(address)
    .bind(among)
    .fetch_all(&mut *db)
    .await?;
    for (id, target) in found {
        sqlx::query("UPDATE subscription_deliveries SET target_value = $2 WHERE id = $1")
            .bind(id)
            .bind(without(&target, address))
            .execute(&mut *db)
            .await?;
    }
    // The error of a mail server can name the address.
    sqlx::query(
        "UPDATE outgoing_messages m SET recipient = '',
             state = CASE WHEN m.state = 'waiting' THEN 'skipped' ELSE m.state END,
             body = CASE WHEN m.state = 'waiting' THEN '{}' ELSE m.body END,
             finished_at = CASE WHEN m.state = 'waiting' THEN now() ELSE m.finished_at END,
             error = CASE WHEN m.state = 'waiting' OR m.error IS NOT NULL
                 THEN 'This account was deleted.' END
         FROM teams t JOIN projects p ON p.id = t.project_id
         WHERE t.id = m.team_id AND m.channel = 'email' AND lower(m.recipient) = lower($1)
             AND ($2::uuid[] IS NULL OR p.organization_id = ANY($2))",
    )
    .bind(address)
    .bind(among)
    .execute(&mut *db)
    .await?;
    Ok(())
}

async fn remove(context: &Context, who: &Who) -> Result<(), ApiError> {
    let mut db = context.postgres.begin().await?;
    let found: Option<String> = sqlx::query_scalar(
        "SELECT target_value FROM subscriptions
         WHERE id = $1 AND target_type = 'email' FOR UPDATE",
    )
    .bind(who.subscription)
    .fetch_optional(&mut *db)
    .await?;
    let Some(target) = found else { return Ok(()) };
    let rest = without(&target, &who.address);
    // Without anybody left, it is over.
    sqlx::query(
        "UPDATE subscriptions SET target_value = CASE WHEN $2 = '' THEN target_value ELSE $2 END,
             deleted = deleted OR $2 = ''
         WHERE id = $1",
    )
    .bind(who.subscription)
    .bind(rest)
    .execute(&mut *db)
    .await?;
    // Reports that are on their way.
    sqlx::query(
        "UPDATE outgoing_messages m SET state = 'skipped', finished_at = now(), body = '{}',
             error = 'This person has unsubscribed.'
         FROM subscription_deliveries d
         WHERE d.id = m.delivery_id AND d.subscription_id = $1 AND m.state = 'waiting'
             AND lower(m.recipient) = lower($2)",
    )
    .bind(who.subscription)
    .bind(&who.address)
    .execute(&mut *db)
    .await?;
    Ok(db.commit().await?)
}
