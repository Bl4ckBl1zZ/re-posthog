//! Who may see a project at the new instance: nobody who could not at the source.
//!
//! There a project is open to all members of the organisation, or private with a list of
//! members, for all its environments together. So a member gets the least of what they may
//! do in any of the environments.

use std::collections::{BTreeMap, BTreeSet};

use super::CopyError;
use super::row::Old;
use crate::check::Ctx;
use crate::check::accounts::{Member, ProjectAccess, Rights, Rule, rights, source_access};
use crate::report::Section;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Project {
    pub organisation: String,
    pub is_private: bool,
    /// Users with an entry of their own, and whether they are admins of the project.
    pub members: BTreeMap<i64, bool>,
}

/// Private in the oldest way: `access_control` of the team, with a list of members.
#[derive(Debug, Default)]
pub struct OldRules {
    pub private: BTreeSet<i64>,
    /// Environment and membership, with the level.
    pub members: BTreeMap<(i64, String), i64>,
}

pub async fn read(ctx: &Ctx<'_>) -> Result<BTreeMap<i64, Project>, CopyError> {
    let mut section = Section::new("access", "");
    let rights = rights(ctx, &mut section).await?;
    // A list that was cut could widen access.
    if let Some(open) = section.unanswered.first() {
        return Err(CopyError::Stop(format!(
            "{}: {}",
            open.question, open.problem
        )));
    }
    let mut old = OldRules::default();
    if ctx.schema.has("posthog_team", "access_control") {
        let sql = "SELECT id::bigint FROM posthog_team WHERE access_control";
        let rows: Vec<(i64,)> = ctx.pg("posthog_team", sql).all().await?;
        old.private.extend(rows.into_iter().map(|row| row.0));
    }
    const LISTED: &str = "ee_explicitteammembership";
    if ctx.schema.has(LISTED, "parent_membership_id") && !old.private.is_empty() {
        let sql = format!("SELECT to_jsonb(t)::text FROM {LISTED} t");
        let rows: Vec<(String,)> = ctx.pg(LISTED, sql).all().await?;
        for (text,) in rows {
            let Some((row, _)) = Old::read(&text) else {
                continue;
            };
            let Some(team) = row.number("team_id") else {
                continue;
            };
            let key = (team, row.id("parent_membership_id"));
            old.members.insert(key, row.number("level").unwrap_or(1));
        }
    }
    Ok(projects(&rights, &old))
}

fn access(
    rights: &Rights,
    old: &OldRules,
    team: &crate::check::accounts::Team,
    member: &Member,
) -> ProjectAccess {
    let by_rules = source_access(team, member, &rights.roles, &rights.rules);
    if member.level >= 8 || !old.private.contains(&team.id) {
        return by_rules;
    }
    let listed = match old.members.get(&(team.id, member.id.clone())) {
        None => ProjectAccess::None,
        Some(level) if *level >= 8 => ProjectAccess::Admin,
        Some(_) => ProjectAccess::Member,
    };
    by_rules.min(listed)
}

fn projects(rights: &Rights, old: &OldRules) -> BTreeMap<i64, Project> {
    let mut environments: BTreeMap<i64, Vec<_>> = BTreeMap::new();
    for team in &rights.teams {
        environments.entry(team.project).or_default().push(team);
    }
    let mut out = BTreeMap::new();
    for (id, teams) in environments {
        let is_of = |rule: &&Rule| {
            rule.resource == "project" && teams.iter().any(|team| team.id == rule.team)
        };
        let rules: Vec<&Rule> = rights.rules.iter().filter(is_of).collect();
        // Also for those who join later.
        let closed = rules.iter().any(|rule| {
            rule.member.is_none()
                && rule.role.is_none()
                && !matches!(rule.level.as_str(), "member" | "admin")
        });
        let mut project = Project {
            organisation: teams[0].organisation.clone(),
            is_private: closed || teams.iter().any(|team| old.private.contains(&team.id)),
            members: BTreeMap::new(),
        };
        let mine = rights
            .members
            .iter()
            .filter(|member| member.organisation == project.organisation && member.level < 8);
        let mut levels = Vec::new();
        for member in mine {
            let all = teams.iter().map(|team| access(rights, old, team, member));
            let least = all.min().unwrap_or(ProjectAccess::None);
            project.is_private |= least == ProjectAccess::None;
            // Without any rule everybody counts as admin at the source. Only who was made
            // one is one here.
            let named = rules.iter().any(|rule| {
                rule.level == "admin"
                    && (rule.member.as_ref() == Some(&member.id)
                        || rule.role.as_ref().is_some_and(|role| {
                            rights.roles.contains(&(role.clone(), member.id.clone()))
                        }))
            });
            let listed = teams.iter().any(|team| {
                let level = old.members.get(&(team.id, member.id.clone()));
                old.private.contains(&team.id) && level.is_some_and(|level| *level >= 8)
            });
            let is_admin = least == ProjectAccess::Admin && (named || listed);
            levels.push((member.user, least, is_admin));
        }
        for (user, least, is_admin) in levels {
            if least > ProjectAccess::None && (project.is_private || is_admin) {
                project.members.insert(user, is_admin);
            }
        }
        out.insert(id, project);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::accounts::Team;

    fn rule(team: i64, level: &str, member: Option<&str>) -> Rule {
        Rule {
            id: "x".into(),
            team,
            stored: team,
            resource: "project".into(),
            resource_id: Some(team.to_string()),
            level: level.into(),
            member: member.map(Into::into),
            role: None,
        }
    }

    fn rights_with(rules: Vec<Rule>) -> Rights {
        let team = |id, project| Team {
            id,
            project,
            organisation: "o".into(),
            most_specific: true,
        };
        let member = |user: i64, level| Member {
            id: format!("m{user}"),
            organisation: "o".into(),
            user,
            level,
        };
        Rights {
            teams: vec![team(1, 1), team(2, 1), team(3, 3)],
            members: vec![member(1, 1), member(2, 1), member(9, 15)],
            roles: BTreeSet::new(),
            rules,
        }
    }

    #[test]
    fn the_least_of_all_environments_counts() {
        // Environment 2 is closed but for user 1, environment 1 of the same project is open.
        let rules = vec![rule(2, "none", None), rule(2, "member", Some("m1"))];
        let found = projects(&rights_with(rules), &OldRules::default());
        assert!(found[&1].is_private);
        assert_eq!(found[&1].members, BTreeMap::from([(1, false)]));
        assert_eq!(
            found[&3],
            Project {
                organisation: "o".into(),
                ..Project::default()
            }
        );
    }

    #[test]
    fn one_person_without_access_makes_it_private() {
        let rules = vec![rule(3, "none", Some("m2")), rule(3, "admin", Some("m1"))];
        let found = projects(&rights_with(rules), &OldRules::default());
        assert!(found[&3].is_private);
        assert_eq!(found[&3].members, BTreeMap::from([(1, true)]));
    }

    #[test]
    fn the_oldest_private_projects_stay_private() {
        let old = OldRules {
            private: BTreeSet::from([3]),
            members: BTreeMap::from([((3, "m2".into()), 8)]),
        };
        let found = projects(&rights_with(Vec::new()), &old);
        assert!(found[&3].is_private && !found[&1].is_private);
        assert_eq!(found[&3].members, BTreeMap::from([(2, true)]));
    }
}
