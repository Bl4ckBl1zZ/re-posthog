//! The stored results of the last batch. Many events change little of the same
//! person, so only the first copy of its properties is whole.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use app_core::persons::{MergeRefusal, PersonMode, PersonResult, Properties};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Serialize, Deserialize)]
struct Stored {
    properties: Vec<Snapshot>,
    results: Vec<Row>,
}

#[derive(Default, Serialize, Deserialize)]
struct Snapshot {
    /// The one that this differs from.
    base: Option<usize>,
    set: Properties,
    unset: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Row {
    event: Uuid,
    person: Uuid,
    created_at: DateTime<Utc>,
    properties: usize,
    mode: PersonMode,
    refused: Option<MergeRefusal>,
    too_large: bool,
}

/// `events` are the uuids of the events, in the order of `results`.
pub(crate) fn encode(
    events: impl Iterator<Item = Uuid>,
    results: &[PersonResult],
) -> std::io::Result<Vec<u8>> {
    let mut properties = Vec::new();
    let mut known = HashMap::new();
    let mut last: HashMap<Uuid, (usize, &Arc<Properties>)> = HashMap::new();
    let mut rows = Vec::with_capacity(results.len());
    for (event, result) in events.zip(results) {
        let next = properties.len();
        let index = *known.entry(Arc::as_ptr(&result.properties)).or_insert(next);
        if index == next {
            let base = last.get(&result.person_id);
            properties.push(snapshot(base.copied(), &result.properties));
        }
        last.insert(result.person_id, (index, &result.properties));
        rows.push(Row {
            event,
            person: result.person_id,
            created_at: result.created_at,
            properties: index,
            mode: result.mode,
            refused: result.refused,
            too_large: result.too_large,
        });
    }
    write(&Stored {
        properties,
        results: rows,
    })
}

fn write(stored: &Stored) -> std::io::Result<Vec<u8>> {
    let mut out = zstd::Encoder::new(Vec::new(), 1)?;
    serde_json::to_writer(std::io::BufWriter::new(&mut out), stored)?;
    out.finish()
}

fn read(stored: &[u8]) -> Result<Stored, Error> {
    let stored = std::io::BufReader::new(zstd::Decoder::new(stored)?);
    Ok(serde_json::from_reader(stored)?)
}

fn snapshot(base: Option<(usize, &Arc<Properties>)>, now: &Properties) -> Snapshot {
    let Some((base, before)) = base else {
        return Snapshot {
            set: now.clone(),
            ..Snapshot::default()
        };
    };
    let changed = now
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(value));
    let gone = before.keys().filter(|key| !now.contains_key(*key));
    Snapshot {
        base: Some(base),
        set: changed
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        unset: gone.cloned().collect(),
    }
}

/// Removes the properties of these persons. The rest stays, because a repeat of the
/// batch must still find it. `None` if there are none.
pub(crate) fn forget(stored: &[u8], persons: &HashSet<Uuid>) -> Result<Option<Vec<u8>>, Error> {
    let mut stored = read(stored)?;
    let nothing = stored.properties.len();
    let mut found = false;
    for row in stored
        .results
        .iter_mut()
        .filter(|row| persons.contains(&row.person))
    {
        found = true;
        row.properties = nothing;
    }
    if !found {
        return Ok(None);
    }
    stored.properties.push(Snapshot::default());
    let mut used = vec![false; stored.properties.len()];
    for row in &stored.results {
        let mut next = Some(row.properties);
        while let Some(index) = next.filter(|index| used.get(*index) == Some(&false)) {
            used[index] = true;
            next = stored.properties[index].base;
        }
    }
    for (snapshot, used) in stored.properties.iter_mut().zip(used) {
        if !used {
            *snapshot = Snapshot::default();
        }
    }
    Ok(Some(write(&stored)?))
}

/// By event uuid. Several results if a batch has the same event more than once.
pub(crate) type ByEvent = HashMap<Uuid, VecDeque<PersonResult>>;

pub(crate) fn decode(stored: &[u8]) -> Result<ByEvent, Error> {
    let stored = read(stored)?;
    let damaged = "stored results are damaged";
    let mut properties: Vec<Arc<Properties>> = Vec::with_capacity(stored.properties.len());
    for snapshot in stored.properties {
        let now = match snapshot.base {
            None => snapshot.set,
            Some(base) => {
                let mut now = Properties::clone(properties.get(base).ok_or(damaged)?);
                now.extend(snapshot.set);
                for key in &snapshot.unset {
                    now.remove(key);
                }
                now
            }
        };
        properties.push(Arc::new(now));
    }
    let mut results = ByEvent::new();
    for row in stored.results {
        let properties = properties.get(row.properties).ok_or(damaged)?;
        results
            .entry(row.event)
            .or_default()
            .push_back(PersonResult {
                person_id: row.person,
                created_at: row.created_at,
                properties: properties.clone(),
                mode: row.mode,
                refused: row.refused,
                too_large: row.too_large,
            });
    }
    Ok(results)
}
