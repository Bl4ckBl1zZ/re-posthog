//! Places of IP addresses.

use std::net::IpAddr;

use crate::persons::Properties;

pub trait GeoIp: Send + Sync {
    /// The `$geoip_*` properties, as PostHog names them. Empty if the address is
    /// not known, or if there is no database.
    fn properties(&self, ip: IpAddr) -> Properties;

    fn status(&self) -> GeoIpStatus {
        GeoIpStatus::default()
    }
}

/// Which database says where an address is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeoIpStatus {
    /// Such as `DBIP-City-Lite`. None if there is no database: then new events have no country.
    pub database: Option<String>,
    /// When it was made, in seconds since 1970.
    pub made_at: Option<u64>,
    /// The one that comes with the server, not a file of `GEOIP_DATABASE`.
    pub is_built_in: bool,
    /// Why the file of `GEOIP_DATABASE` is not used, or not the newest version of it.
    pub problem: Option<String>,
}

impl GeoIpStatus {
    /// In words, if somebody has to do something.
    pub fn warning(&self) -> Option<String> {
        let own = self.problem.as_ref().map(|problem| {
            format!("the file in GEOIP_DATABASE, with the places of addresses, cannot be used: {problem}")
        });
        match (own, &self.database) {
            (own, None) => Some(format!(
                "{}new events get no country and no city, because no file says where an address is. \
                 Set GEOIP_DATABASE",
                own.map(|own| own + ". ").unwrap_or_default()
            )),
            (Some(own), Some(_)) if self.is_built_in => {
                Some(own + ". The built-in one is used instead")
            }
            (Some(own), Some(_)) => Some(own + ". The version from before is still used"),
            (None, Some(_)) => None,
        }
    }
}
