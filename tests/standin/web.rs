//! Remote config and scripts for browsers, and two pages for the browser tests.

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Failure, Shared, flags};

pub fn remote_config(team: &flags::Team) -> Value {
    let recording = json!({
        "endpoint": "/s/", "recorderVersion": "v2", "version": 1, "consoleLogRecordingEnabled": false,
        "sampleRate": null, "minimumDurationMilliseconds": null, "linkedFlag": null,
        "networkPayloadCapture": null, "masking": null, "urlTriggers": [], "urlBlocklist": [],
        "eventTriggers": [], "triggerMatchType": null, "scriptConfig": null, "recordCanvas": false,
        "canvasFps": null, "canvasQuality": null,
    });
    json!({
        "supportedCompression": ["gzip", "gzip-js"], "analytics": {"endpoint": "/i/v0/e/"},
        "hasFeatureFlags": true, "elementsChainAsString": true, "autocapture_opt_out": false,
        "capturePerformance": false, "surveys": false, "heatmaps": false, "captureDeadClicks": false,
        "autocaptureExceptions": false, "productTours": false, "conversations": false,
        "siteApps": [], "defaultIdentifiedOnly": true,
        "sessionRecording": if team.replay { recording } else { false.into() },
    })
}

pub async fn config(
    State(app): State<Shared>,
    Path(token): Path<String>,
) -> Result<Response, Failure> {
    Ok(match flags::team(&app, &token).await? {
        Some(team) => Json(remote_config(&team)).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    })
}

pub async fn config_js(
    State(app): State<Shared>,
    Path(token): Path<String>,
) -> Result<Response, Failure> {
    let Some(team) = flags::team(&app, &token).await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let script = format!(
        "window._POSTHOG_REMOTE_CONFIG = window._POSTHOG_REMOTE_CONFIG || {{}};\
         window._POSTHOG_REMOTE_CONFIG[{}] = {{config: {}, siteApps: []}};",
        json!(team.token),
        remote_config(&team)
    );
    Ok(([(header::CONTENT_TYPE, "application/javascript")], script).into_response())
}

/// `/static/<name>.js` and `/static/<version>/<name>.js`: always the same build.
pub async fn asset(State(app): State<Shared>, Path(path): Path<String>) -> Response {
    let name = path.rsplit('/').next().unwrap_or_default();
    let safe = name.ends_with(".js") && !name.contains("..");
    let Some(directory) = app.assets.as_ref().filter(|_| safe) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(directory.join(name)).await {
        Ok(data) => ([(header::CONTENT_TYPE, "application/javascript")], data).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

const STYLE: &str = "<meta charset=utf-8><meta name=viewport content='width=device-width'>\
    <style>body{font:16px sans-serif;margin:3rem auto;max-width:40rem}label{display:block;margin:1rem 0}\
    td,th{padding:.3rem 1rem;text-align:left}</style>";

pub async fn sign_in_page() -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=en><title>Sign in</title>{STYLE}<h1>Sign in</h1><form>\
         <label>Email <input name=email type=email required></label>\
         <label>Password <input name=password type=password required></label>\
         <button>Sign in</button><p role=alert></p></form><script>\
         document.forms[0].onsubmit = async (event) => {{ event.preventDefault();\
           const body = JSON.stringify(Object.fromEntries(new FormData(event.target)));\
           const reply = await fetch('/api/auth/sign-in',\
             {{method: 'POST', headers: {{'content-type': 'application/json'}}, body}});\
           if (reply.ok) location = '/';\
           else document.querySelector('[role=alert]').textContent = 'Wrong email or password.' }}\
         </script></html>"
    ))
}

pub async fn sign_in(
    State(app): State<Shared>,
    Json(body): Json<Value>,
) -> Result<Response, Failure> {
    let user: Option<(i64, Option<String>)> = sqlx::query_as(
        "SELECT id, password_hash FROM users WHERE lower(email) = lower($1) AND is_active",
    )
    .bind(body["email"].as_str().unwrap_or_default())
    .fetch_optional(&app.postgres)
    .await?;
    let password = body["password"].as_str().unwrap_or_default().to_owned();
    let Some((id, Some(hash))) = user else {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    };
    let right = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    });
    if !right.await? {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }
    let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, verified_at, expires_at) \
         VALUES ($1, $2, now(), now() + interval '1 day')",
    )
    .bind(Sha256::digest(&secret).to_vec())
    .bind(id)
    .execute(&app.postgres)
    .await?;
    let cookie = format!("session={secret}; Path=/; HttpOnly; SameSite=Lax");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({}))).into_response())
}

pub async fn home(State(app): State<Shared>, headers: HeaderMap) -> Result<Response, Failure> {
    let cookies = headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok());
    let secret = cookies.and_then(|all| {
        all.split("; ")
            .find_map(|pair| pair.strip_prefix("session="))
    });
    let user: Option<(String, Option<i64>)> = sqlx::query_as(
        "SELECT u.name, u.last_team_id FROM sessions s JOIN users u ON u.id = s.user_id \
         WHERE s.token_hash = $1 AND s.verified_at IS NOT NULL AND s.expires_at > now()",
    )
    .bind(Sha256::digest(secret.unwrap_or_default()).to_vec())
    .fetch_optional(&app.postgres)
    .await?;
    let Some((name, team)) = user else {
        return Ok(Redirect::to("/signin").into_response());
    };
    let statement = app.clickhouse.statement(
        "SELECT event, toString(count()) AS total FROM events FINAL WHERE team_id = {team:Int64} \
         GROUP BY event ORDER BY count() DESC, event LIMIT 50",
    );
    let rows: Vec<Value> = statement.param("team", team.unwrap_or(0)).rows().await?;
    let escape = |value: &Value| {
        let text = value.as_str().unwrap_or_default();
        text.replace('&', "&amp;").replace('<', "&lt;")
    };
    let rows: String = rows
        .iter()
        .map(|row| {
            format!(
                "<tr><td>{}<td>{}",
                escape(&row["event"]),
                escape(&row["total"])
            )
        })
        .collect();
    let name = escape(&name.into());
    Ok(Html(format!(
        "<!doctype html><html lang=en><title>Events</title>{STYLE}<h1>Events</h1><p>Signed in as {name}\
         <table><tr><th>Event<th>Count{rows}</table></html>"
    ))
    .into_response())
}
