//! Loads scripts and their source maps from the web. The addresses come from anybody who
//! can send events, so nothing in the own network may be reached.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures::StreamExt as _;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Response, Url, header, redirect};

use crate::symbols::Missing;

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_SCRIPT: usize = 20 << 20;
const MAX_MAP: usize = 50 << 20;

pub struct Script {
    pub text: String,
    pub map: String,
}

pub struct Fetcher {
    client: Option<Client>,
    allow_private: bool,
}

struct Public {
    allow_private: bool,
}

impl Resolve for Public {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_private = self.allow_private;
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let found = found.filter(|address| allow_private || is_public(address.ip()));
            let found: Vec<SocketAddr> = found.collect();
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let is_special = ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || matches!((a, b, c), (0 | 224.., ..) | (100, 64..=127, _))
        || matches!((a, b, c), (192, 0, 0) | (198, 18 | 19, _));
    !is_special
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(ip) = ip.to_ipv4_mapped() {
        return is_public_v4(ip);
    }
    // Only this part is in use, but some of it is for reaching IPv4 addresses.
    let [a, b, ..] = ip.segments();
    a & 0xe000 == 0x2000 && a != 0x2002 && !(a == 0x2001 && (b < 0x200 || b == 0xdb8))
}

/// Names are checked when they are looked up.
fn is_allowed(url: &Url, allow_private: bool) -> bool {
    let is_web = ["http", "https"].contains(&url.scheme());
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_start_matches('[').trim_end_matches(']').parse();
    is_web && !host.is_empty() && (allow_private || ip.map_or(true, is_public))
}

fn failed(reason: &str) -> Missing {
    Missing {
        reason: reason.to_owned(),
        may_be_plain: true,
    }
}

impl Fetcher {
    pub fn new(allow_private: bool) -> Self {
        let redirects = redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > 5 || !is_allowed(attempt.url(), allow_private) {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(TIMEOUT)
            .redirect(redirects)
            .dns_resolver(Arc::new(Public { allow_private }))
            .user_agent("source-map-loader")
            .build();
        if let Err(error) = &client {
            tracing::error!(%error, "source maps cannot be loaded from the web");
        }
        Self {
            client: client.ok(),
            allow_private,
        }
    }

    pub async fn script(&self, url: &str) -> Result<Script, Missing> {
        let url = Url::parse(url).map_err(|_| failed("The address of the script is not valid"))?;
        let (text, header) = self.load(&url, MAX_SCRIPT, "script").await?;
        let link = header.or_else(|| link(&text));
        let link = link.ok_or_else(|| failed("The script names no source map"))?;
        let map = match link.strip_prefix("data:") {
            Some(data) => inline(data).ok_or_else(|| failed("The source map cannot be read"))?,
            None => {
                let wrong = |_| failed("The address of the source map is not valid");
                let url = url.join(&link).map_err(wrong)?;
                self.load(&url, MAX_MAP, "source map").await?.0
            }
        };
        Ok(Script { text, map })
    }

    async fn load(
        &self,
        url: &Url,
        most: usize,
        what: &str,
    ) -> Result<(String, Option<String>), Missing> {
        if !is_allowed(url, self.allow_private) {
            return Err(failed(&format!("The address of the {what} is not public")));
        }
        let client = self.client.as_ref();
        let client = client.ok_or_else(|| failed("Loading from the web is not possible"))?;
        let answer = client.get(url.clone()).send().await;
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
        let body = body(answer, most).await;
        let body =
            body.ok_or_else(|| failed(&format!("The {what} is too large or was cut off")))?;
        let text = String::from_utf8(body);
        let text = text.map_err(|_| failed(&format!("The {what} is not text")))?;
        Ok((text, header))
    }
}

async fn body(answer: Response, most: usize) -> Option<Vec<u8>> {
    let mut body = vec![];
    let mut parts = answer.bytes_stream();
    while let Some(part) = parts.next().await {
        let part = part.ok()?;
        if body.len() + part.len() > most {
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
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn only_public_addresses() {
        let is_allowed = |url: &str| is_allowed(&Url::parse(url).unwrap(), false);
        for url in [
            "http://127.0.0.1/a.js",
            "http://0x7f000001/a.js",
            "http://10.1.2.3/",
            "http://169.254.169.254/latest",
            "http://100.64.0.1/",
            "http://0.0.0.0/",
            "http://[::1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://[fd00::1]/",
            "http://[2002:7f00:1::]/",
            "file:///etc/passwd",
        ] {
            assert!(!is_allowed(url), "{url}");
        }
        for url in [
            "https://example.com/",
            "http://1.1.1.1/",
            "http://[2606:4700::1]/",
        ] {
            assert!(is_allowed(url), "{url}");
        }
    }

    #[tokio::test]
    async fn names_of_private_addresses_are_refused() {
        let server = MockServer::start().await;
        Mock::given(path("/a.js"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let url = format!("http://localhost:{}/a.js", server.address().port());
        assert!(Fetcher::new(false).script(&url).await.is_err());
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
        let fetcher = Fetcher::new(true);
        let map = async |name: &str| {
            let script = fetcher.script(&format!("{}{name}", server.uri())).await;
            script
                .map(|script| script.map)
                .map_err(|missing| missing.reason)
        };
        assert_eq!(map("/js/a.js").await.unwrap(), "map a");
        assert_eq!(map("/b.js").await.unwrap(), "map a");
        assert_eq!(map("/c.js").await.unwrap(), "map c");
        assert_eq!(
            map("/d.js").await.unwrap_err(),
            "The script names no source map"
        );
        assert!(map("/none.js").await.unwrap_err().ends_with("status 404"));
    }
}
