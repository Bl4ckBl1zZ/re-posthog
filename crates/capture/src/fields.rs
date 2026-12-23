//! The parts of an event or a batch, before their types are checked.
//!
//! PostHog tries several types on the same JSON and takes the first that fits. Here
//! the text is read once, and the fields are checked for each type.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::intake::{Hold, MAX_EVENTS, Refused};
use crate::json;

type Raw<'a> = Option<&'a RawValue>;

#[derive(Default)]
pub struct Fields<'a> {
    /// `token`, `$token` or `api_key`
    token: Raw<'a>,
    distinct_id: Raw<'a>,
    uuid: Raw<'a>,
    event: Raw<'a>,
    properties: Raw<'a>,
    timestamp: Raw<'a>,
    offset: Raw<'a>,
    set: Raw<'a>,
    set_once: Raw<'a>,
    sent_at: Raw<'a>,
    historical_migration: Raw<'a>,
    batch: Option<Vec<Node<'a>>>,
    /// Fields of an event that are there twice, other than `event`.
    repeated: bool,
    repeated_event: bool,
    repeated_sent_at: bool,
    /// Fields of a batch, other than those of an event.
    repeated_batch: bool,
    token_is_dollar: bool,
}

pub enum Node<'a> {
    Object(Box<Fields<'a>>),
    Array(Vec<Node<'a>>),
    Other,
}

/// Memory for an event while it is read, besides its text.
const NODE_BYTES: usize = 640;

#[derive(Debug)]
pub enum ParseError {
    TooManyEvents,
    Refused(Refused),
    Json(serde_json::Error),
}

/// Reads an object, or an array of objects. `hold` pays for them, and must live as
/// long.
pub fn parse<'a>(text: &'a str, hold: &mut Hold) -> Result<Node<'a>, ParseError> {
    let counter = RefCell::new(Counter {
        left: MAX_EVENTS,
        hold,
        error: None,
    });
    let seed = Seed {
        counter: &counter,
        level: 0,
    };
    let node = seed.deserialize(&mut serde_json::Deserializer::from_str(text));
    node.map_err(|error| {
        let refused = counter.borrow_mut().error.take();
        refused.unwrap_or(ParseError::Json(error))
    })
}

struct Counter<'c> {
    left: usize,
    hold: &'c mut Hold,
    error: Option<ParseError>,
}

impl Counter<'_> {
    fn event(&mut self) -> Result<(), &'static str> {
        self.error = match self.left.checked_sub(1) {
            None => Some(ParseError::TooManyEvents),
            Some(left) => {
                self.left = left;
                let result = self.hold.grow(NODE_BYTES);
                result.err().map(ParseError::Refused)
            }
        };
        match self.error {
            None => Ok(()),
            Some(_) => Err("too many events"),
        }
    }
}

#[derive(Clone, Copy)]
struct Seed<'r, 'c> {
    counter: &'r RefCell<Counter<'c>>,
    /// 0 for the root, 1 for what is inside of an array there.
    level: u8,
}

impl<'de> DeserializeSeed<'de> for Seed<'_, '_> {
    type Value = Node<'de>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Node<'de>, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed<'_, '_> {
    type Value = Node<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an event or a batch")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Node<'de>, E> {
        Ok(Node::Other)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Node<'de>, E> {
        Ok(Node::Other)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Node<'de>, E> {
        Ok(Node::Other)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Node<'de>, E> {
        Ok(Node::Other)
    }

    fn visit_str<E>(self, _: &str) -> Result<Node<'de>, E> {
        Ok(Node::Other)
    }

    fn visit_unit<E>(self) -> Result<Node<'de>, E> {
        Ok(Node::Other)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node<'de>, A::Error> {
        let mut nodes = Vec::new();
        if self.level > 0 {
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
            return Ok(Node::Other);
        }
        let inner = Self { level: 1, ..self };
        while let Some(node) = seq.next_element_seed(inner)? {
            let counted = self.counter.borrow_mut().event();
            counted.map_err(A::Error::custom)?;
            nodes.push(node);
        }
        Ok(Node::Array(nodes))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node<'de>, A::Error> {
        let mut fields = Box::<Fields<'de>>::default();
        while let Some(key) = map.next_key::<&RawValue>()? {
            let key = json::string(key).unwrap_or_default();
            let (slot, repeated) = match &*key {
                "token" | "$token" | "api_key" => {
                    fields.token_is_dollar = key == "$token";
                    (&mut fields.token, &mut fields.repeated)
                }
                "distinct_id" | "$distinct_id" => (&mut fields.distinct_id, &mut fields.repeated),
                "uuid" => (&mut fields.uuid, &mut fields.repeated),
                "event" => (&mut fields.event, &mut fields.repeated_event),
                "properties" => (&mut fields.properties, &mut fields.repeated),
                "timestamp" => (&mut fields.timestamp, &mut fields.repeated),
                "offset" => (&mut fields.offset, &mut fields.repeated),
                "$set" => (&mut fields.set, &mut fields.repeated),
                "$set_once" => (&mut fields.set_once, &mut fields.repeated),
                "sent_at" => (&mut fields.sent_at, &mut fields.repeated_sent_at),
                "historical_migration" => {
                    (&mut fields.historical_migration, &mut fields.repeated_batch)
                }
                "batch" if self.level == 0 => {
                    fields.repeated_batch |= fields.batch.is_some();
                    fields.batch = match map.next_value_seed(self)? {
                        Node::Array(nodes) => Some(nodes),
                        _ => None,
                    };
                    continue;
                }
                _ => {
                    map.next_value::<serde::de::IgnoredAny>()?;
                    continue;
                }
            };
            *repeated |= slot.is_some();
            *slot = Some(map.next_value()?);
        }
        Ok(Node::Object(fields))
    }
}

/// `Err` means that a field has the wrong type.
type Typed<T> = Result<T, ()>;

/// `null` is the same as nothing.
fn text(raw: Raw<'_>) -> Typed<Option<Cow<'_, str>>> {
    match raw {
        Some(raw) if !json::is_null(raw) => json::string(raw).map(Some).ok_or(()),
        _ => Ok(None),
    }
}

fn scalar<T: serde::de::DeserializeOwned>(raw: Raw<'_>) -> Typed<Option<T>> {
    serde_json::from_str(raw.map_or("null", RawValue::get)).map_err(|_| ())
}

fn object(raw: Raw<'_>) -> Typed<Raw<'_>> {
    match raw {
        Some(raw) if json::is_null(raw) => Ok(None),
        Some(raw) if !json::is_object(raw) => Err(()),
        raw => Ok(raw),
    }
}

/// An event or one part of a recording.
pub struct Event<'a> {
    pub token: Option<Cow<'a, str>>,
    /// Any JSON.
    pub distinct_id: Raw<'a>,
    pub uuid: Option<Uuid>,
    /// `None` only for `/engage`.
    pub name: Option<Cow<'a, str>>,
    /// An object.
    pub properties: Raw<'a>,
    pub timestamp: Option<Cow<'a, str>>,
    pub offset: Option<i64>,
    pub set: Raw<'a>,
    pub set_once: Raw<'a>,
    /// Only used for recordings, where any type is allowed.
    pub sent_at: Option<Cow<'a, str>>,
}

pub struct Batch<'a> {
    pub token: Cow<'a, str>,
    pub historical_migration: bool,
    pub sent_at: Option<Cow<'a, str>>,
    pub events: Vec<Event<'a>>,
}

impl<'a> Fields<'a> {
    fn common(&self) -> Typed<Event<'a>> {
        if self.repeated {
            return Err(());
        }
        if self.properties.is_some_and(json::is_null) {
            return Err(());
        }
        Ok(Event {
            token: text(self.token)?,
            distinct_id: self.distinct_id.filter(|id| !json::is_null(id)),
            uuid: match text(self.uuid)? {
                Some(uuid) if !uuid.is_empty() => Some(Uuid::parse_str(&uuid).map_err(|_| ())?),
                _ => None,
            },
            name: None,
            properties: object(self.properties)?,
            timestamp: text(self.timestamp)?,
            offset: scalar(self.offset)?,
            set: object(self.set)?,
            set_once: object(self.set_once)?,
            sent_at: None,
        })
    }

    pub fn event(&self) -> Typed<Event<'a>> {
        if self.repeated_event {
            return Err(());
        }
        let name = self.event.and_then(json::string).ok_or(())?;
        let mut event = self.common()?;
        event.name = Some(name);
        Ok(event)
    }

    /// An event without a name.
    pub fn engage(&self) -> Typed<Event<'a>> {
        self.common()
    }

    pub fn recording(&self) -> Typed<Event<'a>> {
        if self.repeated_sent_at {
            return Err(());
        }
        let mut event = self.event()?;
        event.sent_at = self.sent_at.and_then(json::string);
        Ok(event)
    }

    pub fn batch(&self) -> Typed<Batch<'a>> {
        // A token that is there twice also sets `repeated`, and so do fields that a
        // batch does not have; nobody sends those.
        if self.repeated || self.repeated_batch || self.repeated_sent_at || self.token_is_dollar {
            return Err(());
        }
        Ok(Batch {
            token: self.token.and_then(json::string).ok_or(())?,
            historical_migration: scalar(self.historical_migration)?.unwrap_or(false),
            sent_at: text(self.sent_at)?,
            events: events(self.batch.as_deref().ok_or(())?, Fields::event)?,
        })
    }
}

/// All of them, if each fits.
pub fn events<'a>(
    nodes: &[Node<'a>],
    convert: impl Fn(&Fields<'a>) -> Typed<Event<'a>>,
) -> Typed<Vec<Event<'a>>> {
    let convert = |node: &Node<'a>| match node {
        Node::Object(fields) => convert(fields),
        _ => Err(()),
    };
    nodes.iter().map(convert).collect()
}
