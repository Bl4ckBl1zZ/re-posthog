//! Places of addresses, from a database file in MaxMind's format.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime};

use app_core::geoip::{GeoIp, GeoIpStatus};
use app_core::persons::Properties;
use maxminddb::{MaxMindDbError, Reader, WithinOptions};
use serde::Deserialize;
use serde_json::Value;

type Version = (SystemTime, u64);

/// The database that is a part of the program, see `build.rs`.
#[cfg(built_in_places)]
static BUILT_IN: &[u8] = include_bytes!(env!("GEOIP_FILE"));
#[cfg(not(built_in_places))]
static BUILT_IN: &[u8] = &[];

/// Uses the file of the operator, or the built-in one if there is none that works.
///
/// Reads the file into memory, and again when it has changed. While it checks a new file,
/// both are in memory: for a few seconds once per update, that is 125 MB more for
/// the city database. Without the old one, events would have other places meanwhile.
/// It cannot stay on the disk like the built-in one: somebody can write over it.
#[derive(Clone)]
pub struct MaxMind(Arc<Inner>);

struct Inner {
    built_in: Option<Reader<&'static [u8]>>,
    path: PathBuf,
    every: Duration,
    reader: RwLock<Option<Arc<Reader<Vec<u8>>>>>,
    seen: Mutex<Seen>,
    is_loading: AtomicBool,
}

struct Seen {
    /// Also of a file that could not be read, so that it is reported once.
    version: Option<Version>,
    looked_at: Instant,
    problem: Option<String>,
}

impl MaxMind {
    /// A file that is missing or broken is reported and not an error: it can still come.
    pub fn open(path: Option<&Path>) -> Self {
        Self::open_every(path, Duration::from_secs(60), BUILT_IN)
    }

    fn open_every(path: Option<&Path>, every: Duration, built_in: &'static [u8]) -> Self {
        // Not verified, which would read all of it: the build has checked its bytes.
        let built_in = (!built_in.is_empty()).then(|| Reader::from_source(built_in));
        let built_in = built_in.and_then(|reader| {
            reader
                .inspect_err(|error| tracing::error!(%error, "the built-in places are not valid"))
                .ok()
        });
        let geoip = Self(Arc::new(Inner {
            built_in,
            path: path.map(Path::to_owned).unwrap_or_default(),
            every: if path.is_some() { every } else { Duration::MAX },
            reader: RwLock::default(),
            seen: Mutex::new(Seen {
                version: None,
                looked_at: Instant::now(),
                problem: None,
            }),
            is_loading: AtomicBool::new(false),
        }));
        if path.is_some() {
            geoip.0.load();
        }
        if let Some(warning) = geoip.status().warning() {
            tracing::warn!("{warning}");
        }
        geoip
    }

    /// Looks for a new file from time to time, on a thread of its own.
    fn refresh(&self) {
        let is_due = {
            let seen = self.0.seen.lock().unwrap_or_else(PoisonError::into_inner);
            seen.looked_at.elapsed() >= self.0.every
        };
        if is_due && !self.0.is_loading.swap(true, Ordering::AcqRel) {
            let inner = self.0.clone();
            std::thread::spawn(move || {
                inner.load();
                inner.is_loading.store(false, Ordering::Release);
            });
        }
    }
}

/// Names of the `$geoip_*` properties that this file has for at least one of many addresses.
/// None: it cannot be read.
pub fn names_in(path: &Path) -> Option<BTreeSet<String>> {
    // More than enough: city databases have places in the first few hundred.
    const LOOK_AT: usize = 20_000;
    let reader = Reader::open_readfile(path).ok()?;
    let networks = reader.networks(WithinOptions::default()).ok()?;
    let mut names = BTreeSet::new();
    for network in networks.take(LOOK_AT) {
        let place = network.ok()?.decode::<Place>().ok()?;
        let properties = place.map(properties_of).unwrap_or_default();
        names.extend(properties.into_iter().map(|(name, _)| name));
    }
    Some(names)
}

impl Inner {
    fn own(&self) -> Option<Arc<Reader<Vec<u8>>>> {
        let reader = self.reader.read().unwrap_or_else(PoisonError::into_inner);
        reader.clone()
    }

    fn load(&self) {
        let version = std::fs::metadata(&self.path)
            .and_then(|metadata| Ok((metadata.modified()?, metadata.len())));
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.looked_at = Instant::now();
        let version = match version {
            Ok(version) => version,
            Err(error) => {
                // The one in memory stays.
                let problem = error.to_string();
                if seen.problem.as_ref() != Some(&problem) {
                    tracing::warn!(%error, "cannot read the GeoIP database");
                    seen.problem = Some(problem);
                }
                // Read again when it is back, also if it has not changed.
                seen.version = None;
                return;
            }
        };
        if seen.version == Some(version) {
            return;
        }
        seen.version = Some(version);
        drop(seen);
        let reader = Reader::open_readfile(&self.path);
        // A file that was copied only in part can open and then have broken places.
        let checked = reader.and_then(|reader| reader.verify().map(|()| reader));
        let problem = checked.as_ref().err().map(ToString::to_string);
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .problem = problem;
        match checked {
            Ok(reader) => {
                let kind = &reader.metadata().database_type;
                tracing::info!(kind, "GeoIP database loaded");
                let mut current = self.reader.write().unwrap_or_else(PoisonError::into_inner);
                *current = Some(Arc::new(reader));
            }
            Err(error) => tracing::warn!(%error, "the GeoIP database is not valid"),
        }
    }
}

impl GeoIp for MaxMind {
    fn properties(&self, ip: IpAddr) -> Properties {
        self.refresh();
        let found = match (self.0.own(), &self.0.built_in) {
            (Some(own), _) => find(&own, ip),
            (None, Some(built_in)) => find(built_in, ip),
            (None, None) => return Properties::new(),
        };
        found.unwrap_or_default()
    }

    fn status(&self) -> GeoIpStatus {
        let seen = self.0.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let problem = seen.problem.clone();
        drop(seen);
        let own = self.0.own();
        let metadata = own.as_ref().map(|reader| reader.metadata());
        let built_in = self.0.built_in.as_ref().map(Reader::metadata);
        let used = metadata.or(built_in);
        GeoIpStatus {
            database: used.map(|metadata| metadata.database_type.clone()),
            made_at: used.map(|metadata| metadata.build_epoch),
            is_built_in: own.is_none() && used.is_some(),
            problem,
        }
    }
}

/// The parts of an entry that are used. The databases of other makers store numbers in
/// other types than MaxMind, so all types are taken.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Place {
    city: Named,
    continent: Named,
    country: Named,
    location: Location,
    postal: Named,
    subdivisions: Vec<Named>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Named {
    code: Option<Value>,
    iso_code: Option<Value>,
    names: Names,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Names {
    en: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Location {
    accuracy_radius: Option<Value>,
    latitude: Option<Value>,
    longitude: Option<Value>,
    time_zone: Option<Value>,
}

fn find<S: AsRef<[u8]>>(reader: &Reader<S>, ip: IpAddr) -> Result<Properties, MaxMindDbError> {
    // An IPv4 address that came in over an IPv6 socket.
    let place = reader.lookup(ip.to_canonical())?.decode::<Place>()?;
    Ok(place.map(properties_of).unwrap_or_default())
}

fn properties_of(place: Place) -> Properties {
    let mut properties = Properties::new();
    let mut add = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            properties.insert(format!("$geoip_{name}"), value);
        }
    };
    add("city_name", place.city.names.en);
    add("country_name", place.country.names.en);
    add("country_code", place.country.iso_code);
    add("continent_name", place.continent.names.en);
    add("continent_code", place.continent.code);
    add("postal_code", place.postal.code);
    add("latitude", place.location.latitude);
    add("longitude", place.location.longitude);
    add("accuracy_radius", place.location.accuracy_radius);
    add("time_zone", place.location.time_zone);
    for (n, subdivision) in (1..).zip(place.subdivisions) {
        add(&format!("subdivision_{n}_code"), subdivision.iso_code);
        add(&format!("subdivision_{n}_name"), subdivision.names.en);
    }
    properties
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Writes values as the format has them.
    fn encode(value: &Value, out: &mut Vec<u8>) {
        let mut control = |kind: u8, size: usize| {
            assert!(size < 285);
            let short = size.min(29) as u8;
            if kind > 7 {
                out.extend([short, kind - 7]);
            } else {
                out.push(kind << 5 | short);
            }
            if size >= 29 {
                out.push((size - 29) as u8);
            }
        };
        match value {
            Value::String(text) => {
                control(2, text.len());
                out.extend(text.as_bytes());
            }
            Value::Number(number) if number.is_f64() => {
                control(3, 8);
                out.extend(number.as_f64().unwrap().to_be_bytes());
            }
            Value::Array(items) => {
                control(11, items.len());
                items.iter().for_each(|item| encode(item, out));
            }
            Value::Object(items) => {
                control(7, items.len());
                for (key, value) in items {
                    encode(&json!(key), out);
                    // The reader is strict about the types of the metadata.
                    let (kind, size) = match key.as_str() {
                        "node_count" => (6, 4),
                        "build_epoch" => (9, 8),
                        _ => (5, 2),
                    };
                    match value.as_u64() {
                        Some(number) => {
                            if kind > 7 {
                                out.extend([size as u8, kind - 7]);
                            } else {
                                out.push(kind << 5 | size as u8);
                            }
                            out.extend(&number.to_be_bytes()[8 - size..]);
                        }
                        None => encode(value, out),
                    }
                }
            }
            _ => panic!("not in the format"),
        }
    }

    /// A database that knows one network of 24 bits.
    fn database(network: [u8; 3], place: &Value) -> Vec<u8> {
        const NODES: u32 = 24;
        let mut file = vec![];
        for (depth, bit) in (0..NODES).map(|n| (n, network[n as usize / 8] >> (7 - n % 8) & 1)) {
            // One node per bit. The last leads to the first place, 16 bytes after the
            // tree, and other branches to nothing.
            let next = if depth + 1 == NODES {
                NODES + 16
            } else {
                depth + 1
            };
            let records = if bit == 0 {
                [next, NODES]
            } else {
                [NODES, next]
            };
            records
                .iter()
                .for_each(|record| file.extend(&record.to_be_bytes()[1..]));
        }
        file.extend([0; 16]);
        encode(place, &mut file);
        file.extend(b"\xab\xcd\xefMaxMind.com");
        let metadata = json!({
            "node_count": NODES, "record_size": 24, "ip_version": 4,
            "database_type": "Test-City", "languages": ["en"],
            "binary_format_major_version": 2, "binary_format_minor_version": 0,
            "build_epoch": 1_750_000_000, "description": {"en": "Synthetic"},
        });
        encode(&metadata, &mut file);
        file
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn names_are_those_of_posthog() {
        let place = json!({
            "city": {"names": {"en": "Exampleton", "de": "Beispielstadt"}},
            "continent": {"code": "EU", "names": {"en": "Europe"}},
            "country": {"iso_code": "XX", "names": {"en": "Exampleland"}},
            "location": {"accuracy_radius": 20, "latitude": 1.5, "longitude": -2.5,
                "time_zone": "Europe/Berlin"},
            "postal": {"code": "12345"},
            "subdivisions": [{"iso_code": "A", "names": {"en": "North"}}, {"iso_code": "B"}],
        });
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("city.mmdb");
        std::fs::write(&path, database([203, 0, 113], &place)).unwrap();
        let geoip = MaxMind::open(Some(&path));
        let expected = json!({
            "$geoip_city_name": "Exampleton", "$geoip_country_name": "Exampleland",
            "$geoip_country_code": "XX", "$geoip_continent_name": "Europe",
            "$geoip_continent_code": "EU", "$geoip_postal_code": "12345",
            "$geoip_latitude": 1.5, "$geoip_longitude": -2.5, "$geoip_accuracy_radius": 20,
            "$geoip_time_zone": "Europe/Berlin", "$geoip_subdivision_1_code": "A",
            "$geoip_subdivision_1_name": "North", "$geoip_subdivision_2_code": "B",
        });
        assert_eq!(Value::from(geoip.properties(ip("203.0.113.7"))), expected);
        assert_eq!(
            Value::from(geoip.properties(ip("::ffff:203.0.113.7"))),
            expected
        );
        assert!(geoip.properties(ip("198.51.100.1")).is_empty());
        assert!(geoip.properties(ip("2001:db8::1")).is_empty());
        let names: BTreeSet<String> = expected.as_object().unwrap().keys().cloned().collect();
        assert_eq!(names_in(&path), Some(names));
        assert_eq!(names_in(&directory.path().join("none.mmdb")), None);
    }

    #[test]
    fn a_new_file_is_loaded_and_a_broken_one_is_not() {
        let country = |code: &str| json!({"country": {"iso_code": code}});
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("country.mmdb");
        let geoip = MaxMind::open_every(Some(&path), Duration::ZERO, &[]);
        let code = || {
            geoip
                .properties(ip("203.0.113.7"))
                .remove("$geoip_country_code")
        };
        let becomes = |expected: Option<&str>| {
            let expected = expected.map(Value::from);
            let end = Instant::now() + Duration::from_secs(5);
            while code() != expected {
                assert!(Instant::now() < end, "still {:?}", code());
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        becomes(None);
        std::fs::write(&path, database([203, 0, 113], &country("AA"))).unwrap();
        becomes(Some("AA"));
        let next = database(
            [203, 0, 113],
            &json!({"country": {"iso_code": "BB"}, "x": "y"}),
        );
        for length in [0, 100, next.len() - 1] {
            std::fs::write(&path, &next[..length]).unwrap();
            code();
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(code(), Some("AA".into()), "after {length} bytes");
        }
        std::fs::remove_file(&path).unwrap();
        code();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(code(), Some("AA".into()));
        std::fs::write(&path, next).unwrap();
        becomes(Some("BB"));
    }

    #[test]
    fn without_a_database_nothing_is_known() {
        let geoip = MaxMind::open_every(None, Duration::ZERO, &[]);
        assert!(geoip.properties(ip("203.0.113.7")).is_empty());
        let status = geoip.status();
        assert_eq!(status, GeoIpStatus::default());
        assert!(
            status
                .warning()
                .unwrap()
                .starts_with("new events get no country")
        );
    }

    #[test]
    fn the_file_of_the_operator_wins_over_the_built_in_one() {
        let country = |code: &str| {
            let place = json!({"country": {"iso_code": code}});
            database([203, 0, 113], &place)
        };
        let built_in: &'static [u8] = country("BI").leak();
        let code = |geoip: &MaxMind| {
            geoip
                .properties(ip("203.0.113.7"))
                .remove("$geoip_country_code")
        };
        let geoip = MaxMind::open_every(None, Duration::ZERO, built_in);
        assert_eq!(code(&geoip), Some("BI".into()));
        let status = geoip.status();
        assert_eq!(status.database.as_deref(), Some("Test-City"));
        assert_eq!(status.made_at, Some(1_750_000_000));
        assert!(status.is_built_in && status.warning().is_none());

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("own.mmdb");
        // Missing, then broken, then good, then broken again.
        let open = || MaxMind::open_every(Some(&path), Duration::MAX, built_in);
        let geoip = open();
        assert_eq!(code(&geoip), Some("BI".into()));
        assert!(
            geoip
                .status()
                .warning()
                .unwrap()
                .ends_with("The built-in one is used instead")
        );
        std::fs::write(&path, &country("OW")[..100]).unwrap();
        assert_eq!(code(&open()), Some("BI".into()));
        assert!(
            open()
                .status()
                .warning()
                .unwrap()
                .contains("GEOIP_DATABASE")
        );
        std::fs::write(&path, country("OW")).unwrap();
        let geoip = open();
        assert_eq!(code(&geoip), Some("OW".into()));
        assert!(!geoip.status().is_built_in && geoip.status().warning().is_none());
        std::fs::write(&path, &country("OW")[..100]).unwrap();
        geoip.0.load();
        assert_eq!(code(&geoip), Some("OW".into()));
        assert!(
            geoip
                .status()
                .warning()
                .unwrap()
                .ends_with("The version from before is still used")
        );
        // What the file does not know, the built-in one is not asked for.
        std::fs::write(&path, database([198, 51, 100], &json!({}))).unwrap();
        assert_eq!(code(&open()), None);
    }
}
