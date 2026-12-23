//! Loads scripts and their source maps from the web. The addresses come from anybody who
//! can send events, so nothing in the own network may be reached.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use app_core::network::{Client, Network, Redirects};
use base64::Engine as _;
use futures::StreamExt as _;
use reqwest::{Response, Url, header};

use crate::symbols::Missing;

const TIMEOUT: Duration = Duration::from_secs(5);
const USER_AGENT: &str = "source-map-loader";
const MAX_SCRIPT: usize = 20 << 20;
const MAX_MAP: usize = 50 << 20;

/// Of all scripts and maps that are held at the same time.
const MAX_HELD: usize = 100 << 20;

/// How much memory there is for what comes from the web.
#[derive(Default)]
pub struct Room {
    used: AtomicUsize,
    was_full: AtomicBool,
}

impl Room {
    fn enter(&self, size: usize) -> bool {
        let fits = self.used.fetch_add(size, Ordering::Relaxed) + size <= MAX_HELD;
        if !fits {
            self.was_full.store(true, Ordering::Relaxed);
        }
        fits
    }

    pub fn leave(&self, size: usize) {
        self.used.fetch_sub(size, Ordering::Relaxed);
    }

    /// Something was not loaded only because other things were there.
    pub fn was_full(&self) -> bool {
        self.was_full.load(Ordering::Relaxed)
    }
}

pub struct Script {
    pub text: String,
    pub map: String,
}

pub struct Fetcher(Option<Client>);

/// The only failure that says something about the script: there is none to be found, so
/// maybe it needs none.
pub const NO_MAP: &str = "The script names no source map";

fn failed(reason: &str) -> Missing {
    Missing {
        reason: reason.to_owned(),
        may_be_plain: reason == NO_MAP,
    }
}

impl Fetcher {
    pub fn new(network: &Network) -> Self {
        let client = network.client(TIMEOUT, Redirects::Followed);
        if let Err(error) = &client {
            tracing::error!(%error, "source maps cannot be loaded from the web");
        }
        Self(client.ok())
    }

    pub async fn script(&self, url: &str, room: &Room) -> Result<Script, Missing> {
        let url = Url::parse(url).map_err(|_| failed("The address of the script is not valid"))?;
        let (text, header) = self.load(&url, (room, MAX_SCRIPT), "script").await?;
        let link = match header.or_else(|| link(&text)) {
            Some(link) => link,
            None => self.beside(&url).await.ok_or_else(|| failed(NO_MAP))?,
        };
        let map = match link.strip_prefix("data:") {
            Some(data) => {
                let map = inline(data);
                let map = map.ok_or_else(|| failed("The source map cannot be read"))?;
                room.enter(map.len());
                map
            }
            None => {
                let wrong = |_| failed("The address of the source map is not valid");
                let url = url.join(&link).map_err(wrong)?;
                self.load(&url, (room, MAX_MAP), "source map").await?.0
            }
        };
        Ok(Script { text, map })
    }

    /// The usual address of a map that is not named, if something is there.
    async fn beside(&self, script: &Url) -> Option<String> {
        let mut url = script.clone();
        url.set_path(&format!("{}.map", script.path()));
        let (client, url) = self.0.as_ref()?.to(url.as_str()).ok()?;
        let ask = client.head(url.clone());
        let answer = ask.header(header::USER_AGENT, USER_AGENT).send().await;
        answer.ok()?.status().is_success().then(|| url.into())
    }

    async fn load(
        &self,
        url: &Url,
        limits: (&Room, usize),
        what: &str,
    ) -> Result<(String, Option<String>), Missing> {
        let client = self.0.as_ref();
        let client = client.ok_or_else(|| failed("Loading from the web is not possible"))?;
        let private = |_| failed(&format!("The address of the {what} is not public"));
        let (client, url) = client.to(url.as_str()).map_err(private)?;
        let answer = client.get(url).header(header::USER_AGENT, USER_AGENT);
        let answer = answer.send().await;
        let answer = answer.map_err(|_| failed(&format!("The {what} could not be loaded")))?;
        let status = answer.status();
        if !status.is_success() {
            let reason = format!("The {what} could not be loaded: status {}", status.as_u16());
            return Err(failed(&reason));
        }
        let header = [header::HeaderName::from_static("sourcemap"), {
            header::HeaderName::from_static("x-sourcemap")
        }];
        let header = header
            .iter()
            .find_map(|name| answer.headers().get(name)?.to_str().ok())
            .map(str::to_owned);
        let body = body(answer, limits).await;
        let body =
            body.ok_or_else(|| failed(&format!("The {what} is too large or was cut off")))?;
        let text = String::from_utf8(body);
        let text = text.map_err(|_| failed(&format!("The {what} is not text")))?;
        Ok((text, header))
    }
}

async fn body(answer: Response, (room, most): (&Room, usize)) -> Option<Vec<u8>> {
    let mut body = vec![];
    let mut parts = answer.bytes_stream();
    while let Some(part) = parts.next().await {
        let part = part.ok()?;
        if body.len() + part.len() > most || !room.enter(part.len()) {
            return None;
        }
        body.extend_from_slice(&part);
    }
    Some(body)
}

/// From the comment at the end of the script.
fn link(script: &str) -> Option<String> {
    let mut lines = script.lines().rev();
    let link = lines.find_map(|line| {
        let line = line.trim();
        let link = line.strip_prefix("//# sourceMappingURL=");
        let link = link.or_else(|| line.strip_prefix("//@ sourceMappingURL="));
        link.or_else(|| Some(line.rsplit_once("//# sourceMappingURL=")?.1))
    })?;
    let link = link.trim();
    (!link.is_empty()).then(|| link.to_owned())
}

fn inline(data: &str) -> Option<String> {
    let (kind, data) = data.split_once(',')?;
    if !kind.ends_with(";base64") {
        return None;
    }
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    String::from_utf8(data).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::testing::Trap;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// Anybody can send an event with such addresses.
    #[tokio::test]
    async fn nothing_in_the_own_network_is_loaded() {
        let trap = Trap::new().await;
        let strict = Fetcher::new(&Network::default());
        for url in trap.urls() {
            assert!(
                strict.script(&url, &Room::default()).await.is_err(),
                "{url}"
            );
        }
        // Only the door may be called, but not where the redirect or the script leads.
        let door = Network {
            any: false,
            hosts: "localhost".parse().unwrap(),
        };
        let fetcher = Fetcher::new(&door);
        for url in trap
            .urls()
            .iter()
            .filter(|url| !url.to_lowercase().contains("localhost"))
        {
            let redirect = Trap::redirecting(url).await;
            let script = format!("http://localhost:{}/a.js", redirect.port());
            assert!(
                fetcher.script(&script, &Room::default()).await.is_err(),
                "{url}"
            );
            let server = MockServer::start().await;
            let text = format!("a()\n//# sourceMappingURL={url}\n");
            Mock::given(path("/a.js"))
                .respond_with(ResponseTemplate::new(200).set_body_string(text))
                .expect(1)
                .mount(&server)
                .await;
            let script = format!("http://localhost:{}/a.js", server.address().port());
            let missing = fetcher
                .script(&script, &Room::default())
                .await
                .err()
                .unwrap();
            assert_eq!(
                missing.reason, "The address of the source map is not public",
                "{url}"
            );
        }
        assert_eq!(trap.connections(), 0);
    }

    #[tokio::test]
    async fn maps_by_comment_header_and_data() {
        let server = MockServer::start().await;
        let serve = async |name: &str, answer: ResponseTemplate| {
            Mock::given(path(name))
                .respond_with(answer)
                .mount(&server)
                .await;
        };
        let text = |text: &str| ResponseTemplate::new(200).set_body_string(text);
        serve("/js/a.js", text("a()\n//# sourceMappingURL=a.js.map\n")).await;
        serve("/js/a.js.map", text("map a")).await;
        serve(
            "/b.js",
            text("b()").insert_header("sourcemap", "/js/a.js.map"),
        )
        .await;
        serve(
            "/c.js",
            text("c()//# sourceMappingURL=data:application/json;base64,bWFwIGM="),
        )
        .await;
        serve("/d.js", text("d()")).await;
        serve("/e.js", text("e()")).await;
        serve("/e.js.map", text("map e")).await;
        let network = Network {
            any: true,
            ..Network::default()
        };
        let fetcher = Fetcher::new(&network);
        let map = async |name: &str| {
            let script = fetcher
                .script(&format!("{}{name}", server.uri()), &Room::default())
                .await;
            script
                .map(|script| script.map)
                .map_err(|missing| missing.reason)
        };
        assert_eq!(map("/js/a.js").await.unwrap(), "map a");
        assert_eq!(map("/b.js").await.unwrap(), "map a");
        assert_eq!(map("/c.js").await.unwrap(), "map c");
        assert_eq!(map("/e.js").await.unwrap(), "map e");
        assert_eq!(map("/d.js").await.unwrap_err(), NO_MAP);
        assert!(map("/none.js").await.unwrap_err().ends_with("status 404"));
    }
}
