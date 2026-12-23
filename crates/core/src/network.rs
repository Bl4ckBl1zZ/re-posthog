//! The way out to addresses that people typed in or that came with an event. All of
//! them go through [`Client`], so that nobody can use the server to look around in its own
//! network. `docs/configuration.md` has the settings.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;

pub const PRIVATE: &str = "The address is in a private network, which this server does not call.";

/// Which addresses may be called besides those on the internet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Network {
    /// `ALLOW_PRIVATE_NETWORK`: all but those where a cloud keeps its secrets.
    pub any: bool,
    pub hosts: PrivateHosts,
}

/// `ALLOWED_PRIVATE_HOSTS`: names, addresses and ranges, with commas between them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct PrivateHosts {
    names: BTreeSet<String>,
    ranges: Vec<(IpAddr, u8)>,
}

impl FromStr for PrivateHosts {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut hosts = Self::default();
        for item in text.split(',').map(str::trim).filter(|it| !it.is_empty()) {
            let (address, bits) = match item.split_once('/') {
                Some((address, bits)) => (address, Some(bits.parse::<u8>().map_err(|_| ())?)),
                None => (item, None),
            };
            match address.parse::<IpAddr>() {
                Ok(address) => {
                    let most = if address.is_ipv4() { 32 } else { 128 };
                    let bits = bits.unwrap_or(most);
                    if bits > most {
                        return Err(());
                    }
                    hosts.ranges.push((address, bits));
                }
                Err(_) if bits.is_some() => return Err(()),
                Err(_) => {
                    // In the same form as in an address, and without a port or a path.
                    let url: Url = format!("http://{item}/").parse().map_err(|_| ())?;
                    let host = url.domain().ok_or(())?;
                    if url.port().is_some() || !host.eq_ignore_ascii_case(item) {
                        return Err(());
                    }
                    hosts.names.insert(host.trim_end_matches('.').to_owned());
                }
            }
        }
        Ok(hosts)
    }
}

impl PrivateHosts {
    fn has_name(&self, name: &str) -> bool {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        self.names.contains(&name)
    }

    fn has_address(&self, address: IpAddr) -> bool {
        self.ranges
            .iter()
            .any(|(start, bits)| match (start, address) {
                (IpAddr::V4(start), IpAddr::V4(address)) => {
                    let mask = u32::MAX.checked_shl(32 - u32::from(*bits)).unwrap_or(0);
                    start.to_bits() & mask == address.to_bits() & mask
                }
                (IpAddr::V6(start), IpAddr::V6(address)) => {
                    let mask = u128::MAX.checked_shl(128 - u32::from(*bits)).unwrap_or(0);
                    start.to_bits() & mask == address.to_bits() & mask
                }
                _ => false,
            })
    }
}

/// An address of version 4 that is written as one of version 6.
fn embedded(address: Ipv6Addr) -> Option<Ipv4Addr> {
    let (high, low) = match address.segments() {
        [0, 0, 0, 0, 0, 0 | 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
            (high, low)
        }
        [0x2002, high, low, ..] => (high, low),
        _ => return None,
    };
    Some(Ipv4Addr::from_bits(
        (u32::from(high) << 16) | u32::from(low),
    ))
}

/// Whether an address is one of this machine or of a network that only few can be in. A proxy
/// in front of the server has one, and then all clients seem to have it.
pub fn is_near(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            let [a, b, ..] = address.octets();
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_unspecified()
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(address) => {
            address.is_loopback()
                || address.is_unspecified()
                || address.is_unique_local()
                || address.is_unicast_link_local()
        }
    }
}

/// Whether an address belongs to somebody on the internet.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_documentation()
        || is_of_cloud(address.into())
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19))
        // Multicast, reserved and broadcast.
        || a >= 224)
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    match address.segments() {
        // The oldest form is not in use any more.
        [0, 0, 0, 0, 0, 0, ..] => false,
        _ if embedded(address).is_some() => embedded(address).is_some_and(is_public_v4),
        // Tunnels and other special uses, and documentation.
        [0x2001, second, ..] if second < 0x200 || second == 0xdb8 => false,
        [0x3fff, second, ..] if second < 0x1000 => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

/// Where the machines of a cloud get their passwords. One of them, of Azure, looks like
/// any address on the internet.
fn is_of_cloud(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            address.is_link_local()
                || [
                    Ipv4Addr::new(168, 63, 129, 16),
                    Ipv4Addr::new(100, 100, 100, 200),
                    Ipv4Addr::new(192, 0, 0, 192),
                ]
                .contains(&address)
        }
        IpAddr::V6(address) => {
            address.is_unicast_link_local()
                || address.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254]
                || address.segments() == [0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254]
        }
    }
}

type Found = Pin<Box<dyn Future<Output = std::io::Result<Vec<SocketAddr>>> + Send>>;
type Lookup = Arc<dyn Fn(String) -> Found + Send + Sync>;

impl Network {
    /// `name`: the one that was looked up, if there was one.
    fn allows(&self, address: IpAddr, name: Option<&str>) -> bool {
        let plain = match address {
            IpAddr::V6(long) => embedded(long).map_or(address, IpAddr::V4),
            IpAddr::V4(_) => address,
        };
        is_public(address)
            || self.hosts.has_address(address)
            || self.hosts.has_address(plain)
            || (!is_of_cloud(plain)
                && (self.any || name.is_some_and(|name| self.hosts.has_name(name))))
    }

    /// Checks the form of an address, and refuses it if it is written as a private one.
    /// Names are checked when they are looked up.
    pub fn check(&self, url: &str) -> Result<Url, String> {
        let url: Url = url
            .trim()
            .parse()
            .map_err(|_| "The address is not valid. It starts with https://.".to_owned())?;
        self.check_parsed(&url)?;
        Ok(url)
    }

    fn check_parsed(&self, url: &Url) -> Result<(), String> {
        if !["http", "https"].contains(&url.scheme()) {
            return Err("The address must start with https:// or http://.".into());
        }
        let host = url.host_str().unwrap_or_default();
        let address = host.trim_start_matches('[').trim_end_matches(']').parse();
        match address {
            Ok(address) if !self.allows(address, None) => Err(PRIVATE.into()),
            _ => Ok(()),
        }
    }

    pub fn client(&self, timeout: Duration, redirects: Redirects) -> reqwest::Result<Client> {
        let lookup: Lookup = Arc::new(|name| {
            Box::pin(async move { Ok(tokio::net::lookup_host((name, 0)).await?.collect()) })
        });
        self.client_with(timeout, redirects, lookup)
    }

    fn client_with(
        &self,
        timeout: Duration,
        redirects: Redirects,
        lookup: Lookup,
    ) -> reqwest::Result<Client> {
        let network = Arc::new(self.clone());
        let policy = match redirects {
            Redirects::Refused => Policy::none(),
            Redirects::Followed => {
                let network = network.clone();
                Policy::custom(move |attempt| {
                    let is_fine = network.check_parsed(attempt.url()).is_ok();
                    match is_fine && attempt.previous().len() <= 5 {
                        true => attempt.follow(),
                        false => attempt.stop(),
                    }
                })
            }
        };
        let resolver = Guarded {
            network: network.clone(),
            lookup,
        };
        let inner = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(timeout)
            .pool_idle_timeout(Duration::from_secs(20))
            .redirect(policy)
            // One would look up names itself.
            .no_proxy()
            .dns_resolver(Arc::new(resolver))
            .build()?;
        Ok(Client { inner, network })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redirects {
    Refused,
    /// Each one is checked like the first address.
    Followed,
}

/// Leaves out private addresses at the moment of the connection, which then goes to one
/// of those that are left. A check before that could have seen another answer.
struct Guarded {
    network: Arc<Network>,
    lookup: Lookup,
}

impl Resolve for Guarded {
    fn resolve(&self, name: Name) -> Resolving {
        let network = self.network.clone();
        let found = (self.lookup)(name.as_str().to_owned());
        Box::pin(async move {
            let mut found = found.await?;
            found.retain(|it| network.allows(it.ip(), Some(name.as_str())));
            match found.is_empty() {
                true => Err(PRIVATE.into()),
                false => Ok(Box::new(found.into_iter()) as Addrs),
            }
        })
    }
}

/// For requests to addresses that are not our own.
#[derive(Debug, Clone)]
pub struct Client {
    inner: reqwest::Client,
    network: Arc<Network>,
}

impl Client {
    /// What can send a request to this address, if it may be called. An address that is
    /// written as a number is never looked up, so this check is needed as well.
    pub fn to(&self, url: &str) -> Result<(&reqwest::Client, Url), String> {
        Ok((&self.inner, self.network.check(url)?))
    }
}

/// Whether a request failed because the address is private.
pub fn is_refused(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(inner) = cause {
        if inner.to_string() == PRIVATE {
            return true;
        }
        cause = inner.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Trap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn network(any: bool, hosts: &str) -> Network {
        let hosts = hosts.parse().unwrap();
        Network { any, hosts }
    }

    #[test]
    fn private_addresses_are_known_in_all_forms() {
        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "168.63.129.16",
            "0.0.0.0",
            "100.64.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "192.0.0.8",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12::1",
            "fd00:ec2::254",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:168.63.129.16",
            "64:ff9b::a00:1",
            "64:ff9b:1::a00:1",
            "2002:7f00:1::",
            "2001::1",
            "2001:db8::1",
            "::7f00:1",
            "::101:101",
            "fec0::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in [
            "1.1.1.1",
            "172.32.0.1",
            "2606:4700::1111",
            "2a00:1450::1",
            "64:ff9b::101:101",
            "::ffff:1.1.1.1",
        ] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn addresses_are_checked_when_saving() {
        let strict = Network::default();
        for url in [
            "http://127.0.0.1/",
            "http://[::1]:80/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://0177.0.0.1/",
            "http://127.0.0.1./",
            "http://１２７.0.0.1/",
            "http://a.example@127.0.0.1/",
            "http://169.254.169.254/latest",
            "ftp://a.example/",
            "file:///etc/passwd",
            "a.example",
            "",
        ] {
            assert!(strict.check(url).is_err(), "{url}");
        }
        assert!(strict.check("https://hooks.example.com/x").is_ok());
        assert!(network(true, "").check("http://127.0.0.1:9000/").is_ok());
    }

    #[test]
    fn the_list_opens_only_what_is_in_it() {
        let some = network(false, "10.1.0.0/16, fd12::/32,192.168.1.5 , Ntfy.lan.");
        let may = |address: &str, name| some.allows(address.parse().unwrap(), name);
        for address in ["10.1.2.3", "::ffff:10.1.2.3", "fd12::9", "192.168.1.5"] {
            assert!(may(address, None), "{address}");
        }
        for address in ["10.2.0.1", "192.168.1.6", "fd13::1", "127.0.0.1"] {
            assert!(!may(address, None), "{address}");
            assert!(!may(address, Some("other.lan")), "{address}");
            assert!(may(address, Some("ntfy.lan")), "{address}");
            assert!(may(address, Some("NTFY.lan.")), "{address}");
        }
        for wrong in [
            "10.0.0.0/33",
            "a.lan/8",
            "http://a.lan",
            "a.lan:80",
            "a b",
            "10.0.0",
        ] {
            assert!(wrong.parse::<PrivateHosts>().is_err(), "{wrong}");
        }
        assert_eq!("".parse(), Ok(PrivateHosts::default()));
        assert!(network(false, "0.0.0.0/0").allows("10.0.0.1".parse().unwrap(), None));
    }

    /// Only somebody who writes them down can want them.
    #[test]
    fn the_secrets_of_a_cloud_need_their_own_entry() {
        for address in ["169.254.169.254", "fd00:ec2::254", "::ffff:169.254.169.254"] {
            let address = address.parse().unwrap();
            assert!(!network(true, "a.lan").allows(address, Some("a.lan")));
        }
        let listed = network(false, "169.254.0.0/16");
        assert!(listed.allows("169.254.169.254".parse().unwrap(), None));
    }

    /// Whoever needs another one either calls what the administrator has set, and is added
    /// here, or needs [`Network::client`].
    #[test]
    fn nobody_makes_a_client_without_the_check() {
        let known = [
            // Listens, and calls nobody.
            "api/src/connections.rs",
            "api/src/main.rs",
            // Only in its tests.
            "api/src/server.rs",
            "core/src/clickhouse.rs",
            // The mail server that the administrator has set.
            "core/src/mail.rs",
            "core/src/network.rs",
            "destinations/src/export.rs",
            "ingest/src/mirror.rs",
            "logs/src/mirror.rs",
            "migrate/src/",
            "replay/src/blob/s3.rs",
        ];
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut folders = vec![];
        for folder in std::fs::read_dir(&crates).unwrap() {
            folders.push(folder.unwrap().path().join("src"));
        }
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let name = path.strip_prefix(&crates).unwrap().to_string_lossy();
                let name = name.replace('\\', "/");
                if !name.ends_with(".rs") || name.contains("test") {
                    continue;
                }
                files += 1;
                let text = std::fs::read_to_string(&path).unwrap();
                let makes = [
                    "Client::builder(",
                    "Client::new(",
                    "Client::default(",
                    "ClientBuilder::",
                    "reqwest::blocking",
                    "lookup_host(",
                    "TcpSocket::",
                    "TcpStream::connect",
                    "UdpSocket::",
                    "SmtpTransport",
                    "AmazonS3Builder::",
                    "reqwest::get(",
                ];
                let makes = makes.iter().any(|it| text.contains(it));
                let is_known = known.iter().any(|it| name.starts_with(it));
                assert!(!makes || is_known, "{name}: use Network::client");
            }
        }
        assert!(files > 100, "{files}");
    }

    async fn get(client: &Client, url: &str) -> Result<u16, String> {
        let (client, url) = client.to(url)?;
        let answer = client.get(url).send().await;
        answer.map(|it| it.status().as_u16()).map_err(|error| {
            assert!(is_refused(&error), "{error:?}");
            PRIVATE.into()
        })
    }

    #[tokio::test]
    async fn nothing_reaches_this_machine() {
        let trap = Trap::new().await;
        for redirects in [Redirects::Refused, Redirects::Followed] {
            let client = Network::default().client(TIMEOUT, redirects).unwrap();
            for url in trap.urls() {
                assert_eq!(get(&client, &url).await, Err(PRIVATE.into()), "{url}");
            }
        }
        assert_eq!(trap.connections(), 0);
        // It does count.
        let client = network(true, "").client(TIMEOUT, Redirects::Refused);
        assert_eq!(get(&client.unwrap(), &trap.urls()[0]).await, Ok(200));
        assert_eq!(trap.connections(), 1);
    }

    /// A name with an innocent address for the check and another one for the connection.
    #[tokio::test]
    async fn names_that_change_their_address_do_not_help() {
        let trap = Trap::new().await;
        let public: SocketAddr = "1.1.1.1:0".parse().unwrap();
        let here: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let lookup: Lookup = Arc::new(move |name| {
            let call = count.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                Ok(match (name.as_str(), call) {
                    ("both.example", _) => vec![here, public],
                    (_, 0) => vec![public],
                    _ => vec!["[::1]:0".parse().unwrap(), here],
                })
            })
        });
        let guarded = Guarded {
            network: Arc::default(),
            lookup: lookup.clone(),
        };
        let resolve = async |name: &str| {
            let found = guarded.resolve(name.parse().unwrap()).await;
            found.map(|found| found.collect::<Vec<_>>()).ok()
        };
        assert_eq!(resolve("turns.example").await, Some(vec![public]));
        assert_eq!(resolve("turns.example").await, None);
        // The connection goes to one of these, so the other one must not be there.
        assert_eq!(resolve("both.example").await, Some(vec![public]));

        let client = Network::default().client_with(TIMEOUT, Redirects::Followed, lookup);
        let url = format!("http://turns.example:{}/", trap.port());
        assert_eq!(get(&client.unwrap(), &url).await, Err(PRIVATE.into()));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            4,
            "looked up for the connection"
        );
        assert_eq!(trap.connections(), 0);
    }

    #[tokio::test]
    async fn a_redirect_leads_to_nothing_private() {
        let trap = Trap::new().await;
        // Its name is in the list, but what it leads to is not.
        let some = network(false, "localhost");
        for target in trap
            .urls()
            .iter()
            .filter(|url| !url.to_lowercase().contains("localhost"))
        {
            let door = Trap::redirecting(target).await;
            let url = format!("http://localhost:{}/", door.port());
            for redirects in [Redirects::Refused, Redirects::Followed] {
                let client = some.client(TIMEOUT, redirects).unwrap();
                assert_eq!(get(&client, &url).await, Ok(302), "{target}");
            }
        }
        assert_eq!(trap.connections(), 0);
        let door = Trap::redirecting(&format!("http://localhost:{}/", trap.port())).await;
        let client = some.client(TIMEOUT, Redirects::Followed).unwrap();
        let url = format!("http://localhost:{}/", door.port());
        assert_eq!(get(&client, &url).await, Ok(200));
    }
}
