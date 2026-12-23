//! Events that fit an insight: with the names it asks for, and properties that pass its filters.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, NaiveDate, TimeZone as _, Utc};
use serde_json::{Map, Value, json};

type Properties = BTreeMap<String, String>;

/// What an insight needs. Insights that need the same share their events.
#[derive(Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Needs {
    /// Name and properties of each event. The values are JSON.
    events: Vec<(String, Properties)>,
    of_all: Properties,
    of_person: Properties,
    of_group: Properties,
    /// The first day, if the insight has a fixed one.
    day: Option<NaiveDate>,
}

impl Needs {
    pub fn of(insight: &Value) -> Self {
        let mut needs = Self::default();
        needs.read(insight);
        if needs.events.is_empty() {
            needs.events.push(("$pageview".into(), Properties::new()));
        }
        needs
    }

    fn event(&mut self, name: &Value, node: &Value) {
        let Some(name) = name.as_str().filter(|name| !name.is_empty()) else {
            return;
        };
        let mut own = Properties::new();
        self.filters(&node["properties"], Some(&mut own));
        if let Some(property) = node["math_property"].as_str() {
            own.entry(property.into()).or_insert("7".into());
        }
        let event = (name.to_owned(), own);
        if !self.events.contains(&event) {
            self.events.push(event);
        }
    }

    fn read(&mut self, node: &Value) {
        match node {
            Value::Array(items) => items.iter().for_each(|item| self.read(item)),
            Value::Object(map) => {
                if node["kind"] == "EventsNode" {
                    return self.event(&node["event"], node);
                }
                if node["type"] == "events" && node["id"].is_string() {
                    return self.event(&node["id"], node);
                }
                if let Some(names) = node["includeEventTypes"].as_array() {
                    let special =
                        |name: &&Value| !matches!(name.as_str(), Some("custom_event" | "hogql"));
                    let names = names.iter().filter(special);
                    names.for_each(|name| self.event(name, &Value::Null));
                }
                if let Some(property) = node["math_property"].as_str() {
                    self.of_all.entry(property.into()).or_insert("7".into());
                }
                if let Some(from) = node["date_from"].as_str()
                    && let Some(day) = from.get(..10).and_then(|day| day.parse().ok())
                {
                    self.day = Some(day);
                }
                for (key, value) in map {
                    match key.as_str() {
                        "properties" => self.filters(value, None),
                        _ => self.read(value),
                    }
                }
            }
            _ => {}
        }
    }

    /// Conditions on events go to `own`, or to all events without it.
    fn filters(&mut self, node: &Value, mut own: Option<&mut Properties>) {
        match node {
            Value::Array(items) => {
                for item in items {
                    self.filters(item, own.as_deref_mut());
                }
            }
            Value::Object(_) if node["key"].is_string() => {
                let Some(value) = fitting(node) else { return };
                let of_events = match own {
                    Some(own) => own,
                    None => &mut self.of_all,
                };
                let properties = match node["type"].as_str().unwrap_or("event") {
                    "event" | "feature" => of_events,
                    "person" => &mut self.of_person,
                    "group" => &mut self.of_group,
                    _ => return,
                };
                let key = node["key"].as_str().unwrap().to_owned();
                properties.insert(key, value.to_string());
            }
            Value::Object(_) => self.filters(&node["values"], own),
            _ => {}
        }
    }

    pub fn group(&self) -> Map<String, Value> {
        parsed(&self.of_group)
    }

    /// Everything two persons do: each event twice, one after the other, on several days. Only
    /// the first one was there before last week.
    pub fn events(&self, person: &str) -> Vec<Value> {
        let now = Utc::now();
        let mut events = Vec::new();
        for (person, first) in [(format!("{person}-a"), 9), (format!("{person}-b"), 6)] {
            let mut of_person = Map::new();
            of_person.insert("email".into(), format!("{person}@example.com").into());
            of_person.insert("age".into(), 40.into());
            of_person.extend(parsed(&self.of_person));
            let days = [0, 1, 2, 3, 4, 5, first];
            let mut starts: Vec<DateTime<Utc>> = days.map(|days| now - Duration::days(days)).into();
            if let Some(day) = self.day.filter(|day| *day < now.date_naive()) {
                let start = Utc.from_utc_datetime(&day.and_hms_opt(12, 0, 0).unwrap());
                starts.extend([start, start + Duration::days(1)]);
            }
            for (visit, start) in starts.into_iter().enumerate() {
                let start = start - Duration::minutes(10);
                let seconds = u64::try_from(start.timestamp()).unwrap();
                let time = uuid::Timestamp::from_unix(uuid::NoContext, seconds, 0);
                let session = uuid::Uuid::new_v7(time);
                let twice = self.events.iter().chain(&self.events);
                for ((name, own), step) in twice.zip(0..) {
                    let at = start + Duration::seconds(5 * step);
                    let path = if step == 0 { "/" } else { "/pricing" };
                    let mut properties = json!({
                        "$browser": "Firefox", "$os": "Mac OS X", "$app_version": "1.2.3",
                        "$geoip_country_code": "DE", "$pathname": path, "$screen_name": path,
                        "$current_url": format!("https://example.com{path}"),
                        "$referring_domain": "$direct", "$referrer": "$direct",
                        "price": 9.5 + visit as f64, "currency": "USD", "$session_id": session,
                        "$groups": {"organization": "acme"}, "$feature/beta": "test",
                        "$elements_chain": "a.buy:href=\"/pricing\"nth-child=\"1\"nth-of-type=\"1\"text=\"Buy\"",
                        "$set": of_person,
                    });
                    let all = properties.as_object_mut().unwrap();
                    all.extend(parsed(&self.of_all));
                    all.extend(parsed(own));
                    events.push(json!({"event": name, "distinct_id": person,
                        "uuid": uuid::Uuid::now_v7(), "timestamp": at.to_rfc3339(),
                        "properties": properties}));
                }
            }
        }
        events
    }
}

fn parsed(properties: &Properties) -> Map<String, Value> {
    let parse = |(key, value): (&String, &String)| (key.clone(), value.parse().unwrap());
    properties.iter().map(parse).collect()
}

/// A value that passes the filter. `None` if it takes no value to pass.
fn fitting(filter: &Value) -> Option<Value> {
    let value = &filter["value"];
    let first = value.get(0).unwrap_or(value);
    let number = first
        .as_f64()
        .or_else(|| first.as_str()?.parse().ok())
        .unwrap_or_default();
    Some(match filter["operator"].as_str().unwrap_or("exact") {
        "gt" | "gte" | "min" | "between" => json!(number + 1.0),
        "lt" | "lte" | "max" => json!(number - 1.0),
        "is_set" => json!("something"),
        "is_date_before" => json!("2001-01-01T00:00:00Z"),
        "is_date_after" => json!((Utc::now() - Duration::hours(1)).to_rfc3339()),
        "regex" => {
            let text = first.as_str().unwrap_or_default();
            json!(text.replace(['^', '$', '\\'], "").replace(".*", "x"))
        }
        name if name.contains("not") => return None,
        _ => first.clone(),
    })
}
