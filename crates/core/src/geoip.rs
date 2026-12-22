//! Places of IP addresses.

use std::net::IpAddr;

use crate::persons::Properties;

pub trait GeoIp: Send + Sync {
    /// The `$geoip_*` properties, as PostHog names them. Empty if the address is
    /// not known, or if there is no database.
    fn properties(&self, ip: IpAddr) -> Properties;
}
