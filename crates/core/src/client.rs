//! The address of who is calling, for limits.

use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName};

use crate::network::is_near;

/// The address of a client behind a tunnel, such as that of Cloudflare. `header` is
/// `CLIENT_IP_HEADER`, and `sender` who our last trusted proxy got the request from.
///
/// Anybody can write the header. So it only counts from a sender in a private network, as the end
/// of a tunnel is, and never from an address on the internet. Do not call this with the address of
/// the connection: that is our own proxy, which is private too, whoever is behind it.
pub fn behind_tunnel(header: Option<&HeaderName>, headers: &HeaderMap, sender: IpAddr) -> IpAddr {
    let Some(header) = header.filter(|_| is_near(sender)) else {
        return sender;
    };
    let mut values = headers.get_all(header).iter();
    // With two of them, one can be the client's own.
    let (Some(value), None) = (values.next(), values.next()) else {
        return sender;
    };
    let address = value.to_str().ok();
    let address = address.and_then(|text| text.trim().parse::<IpAddr>().ok());
    address.map_or(sender, |address| address.to_canonical())
}

/// The server puts it into each request, with its trusted proxies taken into account.
/// Without it all clients count as one: a limit that is too strict is better than none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientAddress(pub IpAddr);

impl ClientAddress {
    /// What one customer has: an address, or a /64 of IPv6.
    pub fn network(self) -> IpAddr {
        match self.0.to_canonical() {
            IpAddr::V6(address) => {
                let network = u128::from(address) & !u128::from(u64::MAX);
                Ipv6Addr::from(network).into()
            }
            address => address,
        }
    }
}

impl<S: Sync> FromRequestParts<S> for ClientAddress {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let known = parts.extensions.get::<Self>().copied();
        Ok(known.unwrap_or(Self(Ipv4Addr::UNSPECIFIED.into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_of_a_tunnel_counts_only_from_a_private_network() {
        let header: HeaderName = "CF-Connecting-IP".parse().unwrap();
        let find = |header, sender: &str, lines: &[&'static str]| {
            let mut headers = HeaderMap::new();
            for line in lines {
                headers.append("cf-connecting-ip", line.parse().unwrap());
            }
            behind_tunnel(header, &headers, sender.parse().unwrap()).to_string()
        };
        let told = ["198.51.100.7"];
        assert_eq!(find(None, "10.0.1.5", &told), "10.0.1.5", "off by default");
        for sender in [
            "10.0.1.5",
            "172.18.0.4",
            "127.0.0.1",
            "::ffff:10.0.1.5",
            "fd00::5",
        ] {
            assert_eq!(
                find(Some(&header), sender, &told),
                "198.51.100.7",
                "{sender}"
            );
        }
        for sender in ["203.0.113.9", "2001:db8::9"] {
            assert_eq!(find(Some(&header), sender, &told), sender, "made up");
        }
        let find = |lines: &[&'static str]| find(Some(&header), "10.0.1.5", lines);
        assert_eq!(find(&["2001:db8::7"]), "2001:db8::7");
        assert_eq!(find(&["::ffff:198.51.100.7"]), "198.51.100.7");
        for bad in [
            &[][..],
            &[""],
            &["nobody"],
            &["1.2.3.4, 5.6.7.8"],
            &["1.2.3.4", "5.6.7.8"],
        ] {
            assert_eq!(find(bad), "10.0.1.5", "{bad:?}");
        }
    }
}
