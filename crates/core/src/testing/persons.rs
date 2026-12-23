use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ids::{ProjectId, TeamId};
use crate::persons::{
    GroupChange, ImportReport, ImportedPerson, MAX_ID_CHARS, MAX_PROPERTIES_BYTES, MergeKind,
    MergeRefusal, Person, PersonChange, PersonMode, PersonResult, PersonStore, Properties,
    person_uuid,
};

#[derive(Default)]
struct State {
    persons: HashMap<i64, Person>,
    ids: HashMap<(TeamId, String), i64>,
    groups: HashMap<(TeamId, u8, String), Properties>,
    types: BTreeMap<(ProjectId, u8), String>,
    batches: HashMap<TeamId, (String, Vec<(Uuid, PersonResult)>)>,
    merged: HashMap<(TeamId, Uuid), i64>,
    last_id: i64,
}

/// In-memory fake with the usual cases: create, set, merge, refuse. It does not
/// know illegal ids, and does not find persons for events without processing.
#[derive(Default)]
pub struct MemoryPersons(Mutex<State>);

fn clean(text: &str) -> String {
    text.replace('\0', "\u{fffd}")
}

fn too_long(text: &str) -> bool {
    text.chars().count() > MAX_ID_CHARS
}

fn too_large(properties: &Properties) -> bool {
    serde_json::to_string(properties).unwrap().len() > MAX_PROPERTIES_BYTES
}

fn clean_value(value: Value) -> Value {
    match value {
        Value::String(text) => clean(&text).into(),
        Value::Array(items) => items.into_iter().map(clean_value).collect(),
        Value::Object(properties) => clean_all(properties).into(),
        other => other,
    }
}

fn clean_all(properties: Properties) -> Properties {
    let clean = |(key, value): (String, Value)| (clean(&key), clean_value(value));
    properties.into_iter().map(clean).collect()
}

impl State {
    fn apply(&mut self, team: TeamId, change: PersonChange) -> PersonResult {
        let own = (team, clean(&change.distinct_id));
        if !change.process {
            return PersonResult {
                person_id: person_uuid(team, &own.1),
                created_at: change.timestamp,
                properties: Arc::default(),
                mode: PersonMode::Propertyless,
                refused: None,
                too_large: false,
            };
        }
        let mut refused = None;
        let mut identified = change.identify;
        let merge = change.merge.as_ref();
        let merge = merge.map(|merge| (clean(&merge.source), merge.kind));
        if merge.as_ref().is_some_and(|(source, _)| too_long(source)) {
            refused = Some(MergeRefusal::IllegalId);
        } else if let Some((source, kind)) = merge.filter(|(source, _)| *source != own.1) {
            let source_key = (team, source);
            let source = self.ids.get(&source_key).copied();
            let target = self.ids.get(&own).copied();
            let is_identified = source.is_some_and(|id| self.persons[&id].is_identified);
            match (source, target) {
                (Some(source), Some(target)) if source != target => {
                    if is_identified && kind == MergeKind::Safe {
                        refused = Some(MergeRefusal::SourceIdentified);
                    } else {
                        self.merge(team, source, target);
                    }
                }
                (Some(_), None) if is_identified && kind == MergeKind::Safe => {
                    refused = Some(MergeRefusal::SourceIdentified);
                }
                (Some(source), None) => {
                    self.ids.insert(own.clone(), source);
                }
                _ => {
                    let target = self.find_or_create(&own, &change);
                    self.ids.insert(source_key, target);
                }
            }
            identified |= refused.is_none();
        }
        let id = self.find_or_create(&own, &change);
        let person = self.persons.get_mut(&id).unwrap();
        person.is_identified |= identified;
        let unset = change.unset.iter().map(|key| clean(key));
        let unset: Vec<_> = unset
            .filter(|key| person.properties.contains_key(key))
            .collect();
        let mut properties = person.properties.clone();
        for (key, value) in clean_all(change.set_once) {
            properties.entry(key).or_insert(value);
        }
        properties.extend(clean_all(change.set));
        for key in unset {
            properties.remove(&key);
        }
        let too_large = change.unread.is_some() || too_large(&properties);
        if !too_large {
            person.properties = properties;
        }
        PersonResult {
            person_id: person.uuid,
            created_at: person.created_at,
            properties: Arc::new(person.properties.clone()),
            mode: PersonMode::Full,
            refused,
            too_large,
        }
    }

    fn as_it_is(&self, team: TeamId, change: &PersonChange) -> PersonResult {
        let distinct_id = clean(&change.distinct_id);
        let person = self.ids.get(&(team, distinct_id.clone()));
        let person = person.map(|id| &self.persons[id]);
        let person = person.filter(|_| change.process);
        PersonResult {
            person_id: person.map_or_else(|| person_uuid(team, &distinct_id), |p| p.uuid),
            created_at: person.map_or(change.timestamp, |p| p.created_at),
            properties: Arc::new(person.map(|p| p.properties.clone()).unwrap_or_default()),
            mode: person.map_or(PersonMode::Propertyless, |_| PersonMode::Full),
            refused: None,
            too_large: false,
        }
    }

    fn merge(&mut self, team: TeamId, source: i64, target: i64) {
        let old = self.persons.remove(&source).unwrap();
        for id in self.merged.values_mut().filter(|id| **id == source) {
            *id = target;
        }
        self.merged.insert((team, old.uuid), target);
        for id in self.ids.values_mut().filter(|id| **id == source) {
            *id = target;
        }
        let person = self.persons.get_mut(&target).unwrap();
        person.created_at = person.created_at.min(old.created_at);
        for (key, value) in old.properties {
            person.properties.entry(key).or_insert(value);
        }
    }

    fn import(&mut self, team: TeamId, new: ImportedPerson, report: &mut ImportReport) {
        let mut persons = self.persons.values();
        let ids: Vec<_> = new.distinct_ids.iter().map(|(id, _)| clean(id)).collect();
        // The uuid alone is not enough: another team can have the same one.
        let own = |id: i64| self.ids.iter().any(|((t, _), p)| *t == team && *p == id);
        let existing = persons.find(|person| person.uuid == new.uuid && own(person.id));
        let existing = existing.map(|person| person.id);
        let existing = existing.or(self.merged.get(&(team, new.uuid)).copied());
        let properties = clean_all(new.properties);
        let id = if let Some(id) = existing {
            report.updated += 1;
            let person = self.persons.get_mut(&id).unwrap();
            person.created_at = person.created_at.min(new.created_at);
            person.is_identified |= new.is_identified;
            for (key, value) in properties {
                if key.starts_with("$initial_") {
                    person.properties.insert(key, value);
                } else {
                    person.properties.entry(key).or_insert(value);
                }
            }
            id
        } else {
            report.created += 1;
            self.last_id += 1;
            let person = Person {
                id: self.last_id,
                uuid: new.uuid,
                created_at: new.created_at,
                is_identified: new.is_identified,
                properties,
            };
            self.persons.insert(self.last_id, person);
            self.last_id
        };
        for distinct_id in ids {
            match self.ids.insert((team, distinct_id), id) {
                Some(other) if other != id => {
                    // Its values are newer than the copied ones.
                    let newer = self.persons[&other].clone();
                    self.merge(team, other, id);
                    let person = self.persons.get_mut(&id).unwrap();
                    person.is_identified |= newer.is_identified;
                    let initial = |key: &String| key.starts_with("$initial_");
                    let newer = newer.properties.into_iter();
                    let newer = newer.filter(|(key, _)| !initial(key));
                    person.properties.extend(newer);
                    report.merged += 1;
                }
                _ => {}
            }
        }
    }

    fn find_or_create(&mut self, key: &(TeamId, String), change: &PersonChange) -> i64 {
        if let Some(id) = self.ids.get(key) {
            return *id;
        }
        self.last_id += 1;
        let id = self.last_id;
        let person = Person {
            id,
            uuid: person_uuid(key.0, &key.1),
            created_at: change.timestamp,
            is_identified: false,
            properties: Properties::from_iter([(
                "$creator_event_uuid".to_owned(),
                change.event_uuid.to_string().into(),
            )]),
        };
        self.persons.insert(id, person);
        self.ids.insert(key.clone(), id);
        id
    }
}

#[async_trait]
impl PersonStore for MemoryPersons {
    async fn apply(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
    ) -> Result<Vec<PersonResult>, ApiError> {
        let mut state = self.0.lock().unwrap();
        if let Some((last, stored)) = state.batches.get(&team)
            && last == batch
        {
            let mut stored = stored.clone();
            let results = changes.into_iter().map(|change| {
                let index = stored.iter().position(|(id, _)| *id == change.event_uuid);
                match index {
                    Some(index) => stored.remove(index).1,
                    None => state.as_it_is(team, &change),
                }
            });
            return Ok(results.collect());
        }
        let results = changes
            .into_iter()
            .map(|change| (change.event_uuid, state.apply(team, change.read())));
        let results: Vec<_> = results.collect();
        state.batches.insert(team, (batch.into(), results.clone()));
        Ok(results.into_iter().map(|(_, result)| result).collect())
    }

    async fn import(
        &self,
        team: TeamId,
        persons: Vec<ImportedPerson>,
    ) -> Result<ImportReport, ApiError> {
        let mut state = self.0.lock().unwrap();
        let mut report = ImportReport::default();
        for person in persons {
            state.import(team, person, &mut report);
        }
        Ok(report)
    }

    async fn apply_groups(&self, team: TeamId, changes: Vec<GroupChange>) -> Result<(), ApiError> {
        let mut state = self.0.lock().unwrap();
        for change in changes {
            let key = (team, change.type_index, clean(&change.key));
            let mut group = state.groups.get(&key).cloned().unwrap_or_default();
            group.extend(clean_all(change.read()));
            if !too_long(&key.2) && !too_large(&group) {
                state.groups.insert(key, group);
            }
        }
        Ok(())
    }

    async fn group_index(
        &self,
        project: ProjectId,
        group_type: &str,
    ) -> Result<Option<u8>, ApiError> {
        let group_type = clean(group_type);
        if too_long(&group_type) {
            return Ok(None);
        }
        let known = self.group_types(project).await?;
        if let Some((_, index)) = known.iter().find(|(name, _)| *name == group_type) {
            return Ok(Some(*index));
        }
        let index = u8::try_from(known.len()).unwrap();
        if index == 5 {
            return Ok(None);
        }
        let mut state = self.0.lock().unwrap();
        state.types.insert((project, index), group_type);
        Ok(Some(index))
    }

    async fn group_types(&self, project: ProjectId) -> Result<Vec<(String, u8)>, ApiError> {
        let state = self.0.lock().unwrap();
        let own = state.types.iter().filter(|((id, _), _)| *id == project);
        Ok(own
            .map(|((_, index), name)| (name.clone(), *index))
            .collect())
    }

    async fn person(&self, team: TeamId, distinct_id: &str) -> Result<Option<Person>, ApiError> {
        let state = self.0.lock().unwrap();
        let id = state.ids.get(&(team, clean(distinct_id)));
        Ok(id.map(|id| state.persons[id].clone()))
    }

    async fn group_properties(
        &self,
        team: TeamId,
        type_index: u8,
        key: &str,
    ) -> Result<Option<Properties>, ApiError> {
        let state = self.0.lock().unwrap();
        Ok(state.groups.get(&(team, type_index, clean(key))).cloned())
    }
}

#[cfg(test)]
#[tokio::test]
async fn keeps_the_contract() {
    super::check_person_store_contract(&MemoryPersons::default(), &super::teams()).await;
}
