//! Projects, who may see what, and who can still sign in.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::{CheckError, Ctx, Look, look};
use crate::hashes::{ApiKey, Password};
use crate::progress::Severity;
use crate::report::{Found, Section};

/// Lists are read up to these numbers. If one is full, the question stays open.
const MOST_TEAMS: usize = 10_000;
const MOST: usize = 100_000;

/// `"name"` if the table has the column, else `instead`.
fn column(ctx: &Ctx<'_>, table: &str, name: &str, instead: &str) -> String {
    if ctx.schema.has(table, name) {
        format!("\"{name}\"")
    } else {
        instead.to_owned()
    }
}

/// A list of ids for a finding, short.
pub fn ids(list: impl IntoIterator<Item = impl ToString>) -> String {
    let list: Vec<String> = list.into_iter().map(|id| id.to_string()).collect();
    let more = list.len().saturating_sub(20);
    let mut text = list[..list.len() - more].join(", ");
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    text
}

pub async fn tenancy(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let organisations = ctx.count("posthog_organization", "true").await?;
    section.fact("organisations", organisations);
    if ctx
        .schema
        .has("posthog_organization", "is_pending_deletion")
    {
        let leaving = ctx
            .found("posthog_organization", "is_pending_deletion")
            .await?;
        let reason = "is being deleted at the source and is not copied";
        section.warn("organisations", "", reason, leaving);
        section.skip(
            "organisations",
            "being deleted at the source",
            leaving.count,
        );
    }
    let has = |name: &str, instead: &str| column(ctx, "posthog_team", name, instead);
    let sql = format!(
        "SELECT id::bigint, {}::bigint, {}::text, {}, {}::text, left(api_token, 4) = 'phc_', \
         {} IS NOT NULL OR {} IS NOT NULL FROM posthog_team ORDER BY id LIMIT {MOST_TEAMS}",
        has("project_id", "id"),
        if ctx.schema.has("posthog_team", "modifiers") {
            "modifiers->>'personsOnEventsMode'"
        } else {
            "NULL"
        },
        has("anonymize_ips", "false"),
        has("drop_events_older_than", "NULL"),
        has("secret_api_token", "NULL"),
        has("secret_api_token_backup", "NULL"),
    );
    type Team = (i64, i64, Option<String>, bool, Option<String>, bool, bool);
    let teams: Vec<Team> = ctx.pg("posthog_team", sql).all().await?;
    section.whole_list("environments", &teams, MOST_TEAMS);
    let mut projects: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (id, project, ..) in &teams {
        projects.entry(*project).or_default().push(*id);
    }
    section.fact("projects", projects.len());
    section.fact("environments", teams.len());
    let several = projects.iter().filter(|(_, teams)| teams.len() > 1);
    for (project, teams) in several {
        let reason = "has several environments. They are kept, and share access rules, cohorts \
                      and actions at the new instance";
        section.warn(
            "projects",
            &format!("project {project}"),
            reason,
            Found::of(teams),
        );
        section.fact(format!("environments of project {project}"), teams.clone());
    }
    let old = Found::of(teams.iter().filter(|team| !team.5).map(|team| team.0));
    let reason = "old project tokens without prefix. They are copied as they are";
    section.info("projects", "", reason, old);
    let plain = Found::of(teams.iter().filter(|team| team.6).map(|team| team.0));
    let reason = "secret project tokens in plain text. Only their hash is copied";
    section.info("projects", "", reason, plain);
    let anonymous: Vec<i64> = teams.iter().filter(|team| team.3).map(|t| t.0).collect();
    if !anonymous.is_empty() {
        let reason =
            "remove client addresses. Keep this setting equal on both sides while mirroring";
        section.info(
            "projects",
            &format!("environments {}", ids(&anonymous)),
            reason,
            Found::of(&anonymous),
        );
    }
    let dropping: Vec<i64> = teams
        .iter()
        .filter(|t| t.4.is_some())
        .map(|t| t.0)
        .collect();
    if !dropping.is_empty() {
        let reason =
            "drop old events. The old instance also drops mirrored events that arrive late";
        section.warn(
            "projects",
            &format!("environments {}", ids(&dropping)),
            reason,
            Found::of(&dropping),
        );
    }
    modes(
        ctx,
        section,
        &teams.iter().map(|t| (t.0, t.2.clone())).collect::<Vec<_>>(),
    )
    .await?;
    if ctx.has_table("posthog_organizationinvite") {
        let expired = "created_at < now() - interval '3 days'";
        let expired = ctx.count("posthog_organizationinvite", expired).await?;
        section.skip("invites", "expired", expired.rows);
    }
    Ok(())
}

/// The mode of environments that have none of their own.
pub async fn default_mode(ctx: &Ctx<'_>) -> Result<&'static str, CheckError> {
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    if ctx.has_table("posthog_instancesetting") {
        let sql = "SELECT key::text, raw_value::text FROM posthog_instancesetting \
                   WHERE key LIKE '%PERSON\\_ON\\_EVENTS%'";
        let rows: Vec<(String, String)> = ctx.pg("posthog_instancesetting", sql).all().await?;
        settings.extend(rows.into_iter().map(|(key, value)| {
            let name = key.rsplit(':').next().unwrap_or_default().to_owned();
            (name, value)
        }));
    }
    for name in ["PERSON_ON_EVENTS_OVERRIDE", "PERSON_ON_EVENTS_V2_OVERRIDE"] {
        if let Some(value) = ctx.config.posthog_setting(name) {
            settings.insert(name.into(), value.into());
        }
    }
    let on = |name: &str| {
        let value = settings
            .get(name)
            .map(|value| value.trim_matches('"').to_lowercase());
        value.is_some_and(|value| matches!(value.as_str(), "true" | "1" | "t"))
    };
    // Order of posthog/models/team/team.py.
    Ok(
        if on("PERSON_ON_EVENTS_V2_OVERRIDE") || on("PERSON_ON_EVENTS_V2_ENABLED") {
            "person_id_override_properties_on_events"
        } else if on("PERSON_ON_EVENTS_OVERRIDE") || on("PERSON_ON_EVENTS_ENABLED") {
            "person_id_no_override_properties_on_events"
        } else {
            "person_id_override_properties_joined"
        },
    )
}

/// Whether person properties in filters are those of today or of the event. 3.5.
async fn modes(
    ctx: &Ctx<'_>,
    section: &mut Section,
    teams: &[(i64, Option<String>)],
) -> Result<(), CheckError> {
    let default = default_mode(ctx).await?;
    section.fact("default mode for person properties", default);
    let mut rows = Vec::new();
    for (team, mode) in teams {
        let mode = mode.as_deref().unwrap_or(default);
        let item = format!("environment {team}");
        let target = match mode {
            "person_id_override_properties_joined" => "today's",
            "person_id_override_properties_on_events" => "at the time of the event",
            "disabled" | "person_id_no_override_properties_on_events" => {
                let reason = "uses a mode for persons that ignores merges or stored persons. \
                              Unique users will differ";
                section.warn("projects", &item, reason, 1);
                if mode == "disabled" {
                    "today's"
                } else {
                    "at the time of the event"
                }
            }
            _ => {
                let reason = "has an unknown mode for person properties. Numbers with filters on \
                              persons can differ";
                section.warn("projects", &item, reason, 1);
                "unknown"
            }
        };
        rows.push(vec![json!(team), json!(mode), json!(target)]);
    }
    let columns = [
        "environment",
        "mode at the source",
        "person properties in filters",
    ];
    section.table("Person properties", &columns, rows);
    Ok(())
}

/// A row of `ee_accesscontrol`.
#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    /// The environment that the rule is about.
    pub team: i64,
    /// The one that it is stored under. For access to a project they can differ.
    pub stored: i64,
    pub resource: String,
    pub resource_id: Option<String>,
    pub level: String,
    pub member: Option<String>,
    pub role: Option<String>,
}

/// A member of an organisation, without name or address.
#[derive(Debug, Clone)]
pub struct Member {
    pub id: String,
    pub organisation: String,
    pub user: i64,
    pub level: i64,
}

#[derive(Debug, Clone)]
pub struct Team {
    pub id: i64,
    pub project: i64,
    pub organisation: String,
    /// The most specific rule wins, not the highest level.
    pub most_specific: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectAccess {
    None,
    Member,
    Admin,
}

fn project_level(text: &str) -> Option<ProjectAccess> {
    match text {
        "none" => Some(ProjectAccess::None),
        "member" => Some(ProjectAccess::Member),
        "admin" => Some(ProjectAccess::Admin),
        _ => None,
    }
}

/// What a member may do in an environment at the source.
pub fn source_access(
    team: &Team,
    member: &Member,
    roles: &BTreeSet<(String, String)>,
    rules: &[Rule],
) -> ProjectAccess {
    if member.level >= 8 {
        return ProjectAccess::Admin;
    }
    let own_id = team.id.to_string();
    let mut own = Vec::new();
    let mut by_role = Vec::new();
    let mut default = Vec::new();
    let of_team = rules.iter().filter(|rule| {
        rule.team == team.id
            && rule.resource == "project"
            && rule.resource_id.as_ref().is_none_or(|id| *id == own_id)
    });
    for rule in of_team {
        let level = project_level(&rule.level).unwrap_or(ProjectAccess::None);
        match (&rule.member, &rule.role) {
            (Some(id), _) if *id == member.id => own.push(level),
            (None, Some(role)) if roles.contains(&(role.clone(), member.id.clone())) => {
                by_role.push(level);
            }
            (None, None) => default.push(level),
            _ => {}
        }
    }
    let highest = |list: &[ProjectAccess]| list.iter().copied().max();
    let found = if team.most_specific {
        highest(&own).or(highest(&by_role)).or(highest(&default))
    } else {
        [own, by_role, default].concat().into_iter().max()
    };
    // Without any rule every member has access.
    found.unwrap_or(ProjectAccess::Admin)
}

/// Members who would see an environment that is closed to them today, because the
/// new instance has one list of members for all environments of a project.
fn widened(
    teams: &[Team],
    members: &[Member],
    roles: &BTreeSet<(String, String)>,
    rules: &[Rule],
) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for member in members {
        let mine = teams
            .iter()
            .filter(|t| t.organisation == member.organisation);
        let mut projects: BTreeMap<i64, Vec<(i64, ProjectAccess)>> = BTreeMap::new();
        for team in mine {
            let access = source_access(team, member, roles, rules);
            projects
                .entry(team.project)
                .or_default()
                .push((team.id, access));
        }
        for environments in projects.values() {
            let any = environments.iter().any(|(_, a)| *a > ProjectAccess::None);
            let closed = environments
                .iter()
                .filter(|(_, a)| *a == ProjectAccess::None);
            if any {
                out.extend(closed.map(|(team, _)| (*team, member.user)));
            }
        }
    }
    out
}

/// Who may do what at the source.
pub struct Rights {
    pub teams: Vec<Team>,
    pub members: Vec<Member>,
    /// Role and membership.
    pub roles: BTreeSet<(String, String)>,
    pub rules: Vec<Rule>,
}

pub async fn rights(ctx: &Ctx<'_>, section: &mut Section) -> Result<Rights, CheckError> {
    let mut rules = Vec::new();
    if ctx.has_table("ee_accesscontrol") {
        type Row = (
            String,
            i64,
            String,
            Option<String>,
            String,
            Option<String>,
            Option<String>,
        );
        let rows: Vec<Row> = ctx
            .pg(
                "ee_accesscontrol",
                format!(
                    "SELECT id::text, team_id::bigint, resource::text, resource_id::text, \
                     access_level::text, organization_member_id::text, role_id::text \
                     FROM ee_accesscontrol ORDER BY id LIMIT {MOST}"
                ),
            )
            .all()
            .await?;
        section.whole_list("access rules", &rows, MOST);
        rules = rows
            .into_iter()
            .map(|(id, stored, resource, resource_id, level, member, role)| {
                // A rule for access to a project names the environment itself.
                let about = resource_id.as_deref().filter(|_| resource == "project");
                Rule {
                    id,
                    team: about.and_then(|id| id.parse().ok()).unwrap_or(stored),
                    stored,
                    resource,
                    resource_id,
                    level,
                    member,
                    role,
                }
            })
            .collect();
    }
    section.fact("access rules", rules.len());
    let project_column = column(ctx, "posthog_team", "project_id", "id");
    let specific = column(
        ctx,
        "posthog_organization",
        "uses_most_specific_access_resolution",
        "false",
    );
    let sql = format!(
        "SELECT t.id::bigint, t.{project_column}::bigint, t.organization_id::text, \
         coalesce((SELECT {specific} FROM posthog_organization o WHERE o.id = t.organization_id), \
         false) FROM posthog_team t ORDER BY t.id LIMIT {MOST_TEAMS}"
    );
    let teams: Vec<(i64, i64, String, bool)> = ctx.pg("posthog_team", sql).all().await?;
    section.whole_list("environments", &teams, MOST_TEAMS);
    let teams: Vec<Team> = teams
        .into_iter()
        .map(|(id, project, organisation, most_specific)| Team {
            id,
            project,
            organisation,
            most_specific,
        })
        .collect();
    let members: Vec<(String, String, i64, i64)> = ctx
        .pg(
            "posthog_organizationmembership",
            format!(
                "SELECT m.id::text, m.organization_id::text, m.user_id::bigint, m.level::bigint \
                 FROM posthog_organizationmembership m ORDER BY m.id LIMIT {MOST}"
            ),
        )
        .all()
        .await?;
    section.whole_list("memberships", &members, MOST);
    let members: Vec<Member> = members
        .into_iter()
        .map(|(id, organisation, user, level)| Member {
            id,
            organisation,
            user,
            level,
        })
        .collect();
    let mut roles = BTreeSet::new();
    if ctx.has_table("ee_rolemembership") {
        let sql = format!(
            "SELECT r.role_id::text, coalesce(r.organization_member_id::text, \
             (SELECT m.id::text FROM posthog_organizationmembership m, ee_role e \
              WHERE e.id = r.role_id AND m.organization_id = e.organization_id \
              AND m.user_id = r.user_id)) FROM ee_rolemembership r LIMIT {MOST}"
        );
        let sql = if ctx
            .schema
            .has("ee_rolemembership", "organization_member_id")
        {
            sql
        } else {
            sql.replace("r.organization_member_id::text", "NULL")
        };
        let rows: Vec<(String, Option<String>)> = ctx.pg("ee_rolemembership", sql).all().await?;
        section.whole_list("members of roles", &rows, MOST);
        roles.extend(
            rows.into_iter()
                .filter_map(|(role, member)| Some((role, member?))),
        );
        let found = Found::of(
            roles
                .iter()
                .map(|(role, member)| format!("{role}/{member}")),
        );
        section.info("access", "", "members with a role", found);
    }
    Ok(Rights {
        teams,
        members,
        roles,
        rules,
    })
}

/// Access rules that the new instance cannot express. It has the levels of an
/// organisation and private projects. Leaving out a rule would widen access without
/// anybody noticing, so each kind stops the migration.
pub async fn access(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let unknown = "level NOT IN (1, 8, 15)";
    let unknown = ctx.found("posthog_organizationmembership", unknown).await?;
    let reason =
        "memberships with an unknown level. Give these members another level at the source";
    section.block("access", "", reason, unknown);

    let Rights {
        teams,
        members,
        roles,
        rules,
    } = rights(ctx, section).await?;
    judge_rules(section, &rules);
    let wider = widened(&teams, &members, &roles, &rules);
    let mut by_team: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (team, user) in wider {
        by_team.entry(team).or_default().push(user);
    }
    for (team, users) in &by_team {
        let reason = "is closed to members who may use another environment of the same project. \
                      The new instance has one member list per project, so they would see it. \
                      Move it into a project of its own, or accept that they see it";
        section.block(
            "access",
            &format!("environment {team}"),
            reason,
            Found::of(users),
        );
        section.fact(
            format!("users who would newly see environment {team}"),
            ids(users),
        );
    }
    let closed: Vec<i64> = teams
        .iter()
        .filter(|team| {
            rules.iter().any(|rule| {
                rule.team == team.id
                    && rule.resource == "project"
                    && rule.member.is_none()
                    && rule.role.is_none()
                    && rule.level == "none"
            })
        })
        .map(|team| team.id)
        .collect();
    if !closed.is_empty() {
        let reason = "private. They become private projects with the members who have access today";
        section.info(
            "access",
            &format!("environments {}", ids(&closed)),
            reason,
            Found::of(&closed),
        );
    }
    old_rules(ctx, section).await?;
    organisation_limits(ctx, section).await
}

const UNKNOWN_LEVEL: &str = "unknown access level, so people could get more rights than today. Set \
                             this rule again at the source, or remove it";

fn judge_rules(section: &mut Section, rules: &[Rule]) {
    for rule in rules {
        // The whole rule: a change makes it another one, which nobody has accepted.
        let this = Found::of([format!("{} {rule:?}", rule.id)]);
        let environment = format!("environment {}", rule.team);
        if rule.stored != rule.team {
            let reason = "a rule for access to this environment is stored under another one. It \
                          is read here as a rule for this one. Look at both, and store it again";
            section.block("access", &environment, reason, this);
        }
        if rule.resource == "project" {
            if project_level(&rule.level).is_none() {
                let item = format!("{environment}, project, level {}", rule.level);
                section.block("access", &item, UNKNOWN_LEVEL, this);
            }
            if rule.role.is_none() && rule.member.is_none() && rule.level == "member" {
                let reason = "every member of the organisation may enter, by a rule and not only \
                              by default. It is the same at the new instance";
                section.info("access", &environment, reason, this);
            }
            if rule.role.is_some() {
                let reason = "roles give access to projects. The new instance has no roles: their \
                              members of today are copied, and later changes to a role have no effect";
                section.warn("access", &environment, reason, this);
            }
            if rule.member.is_some() && rule.level == "none" {
                let reason = "single members are shut out of a project. The new instance can only \
                              list who may enter. Make the project private at the source and list \
                              the members, or accept that these may enter";
                section.block("access", &environment, reason, this);
            }
            continue;
        }
        let whole = if rule.resource_id.is_some() {
            "single "
        } else {
            "all "
        };
        let item = format!("{environment}, {whole}{}, {}", rule.resource, rule.level);
        match rule.level.as_str() {
            // What every member of a project may do at the new instance anyway.
            "editor" | "manager" => {
                let reason =
                    "rules that give more than the default. Everybody may edit there anyway";
                section.info("access", &item, reason, this);
            }
            "none" | "viewer" => {
                let reason = "rules that keep people from seeing or changing something. The new \
                              instance has no such rules, so access would widen. Make the project \
                              private and list who may enter, or accept it";
                section.block("access", &item, reason, this);
            }
            _ => section.block("access", &item, UNKNOWN_LEVEL, this),
        }
    }
}

/// Older ways to limit access, and rules for single properties. If any of them holds
/// rows, a person has to look at it.
async fn old_rules(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let list = [
        rule(
            "ee_explicitteammembership",
            "",
            "true",
            "members of private projects, old form. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
        rule(
            "ee_dashboardprivilege",
            "",
            "true",
            "rights on single dashboards, old form. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
        rule(
            "ee_featureflagroleaccess",
            "",
            "true",
            "rights of roles on flags, old form. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
        rule(
            "ee_organizationresourceaccess",
            "",
            "access_level < 37",
            "limits for flags and other resources, old form. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
        rule(
            "access_control_propertyaccesscontrol",
            "",
            "true",
            "properties hidden from some people. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
        rule(
            "posthog_dashboard",
            "restriction_level",
            "NOT deleted AND restriction_level > 21",
            "dashboards that only some may edit, old form. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
        rule(
            "posthog_team",
            "access_control",
            "access_control",
            "private projects, old form. The new instance has no such rules, so access could widen. Look at each, and accept it if that is fine",
        ),
    ];
    look(ctx, section, &list).await
}

/// Something of the source that limits what people may do.
fn rule(
    table: &'static str,
    column: &'static str,
    condition: &'static str,
    reason: &'static str,
) -> Look {
    Look {
        table,
        column,
        condition,
        severity: Severity::Blocker,
        entity: "access",
        reason,
    }
}

/// Switches of an organisation that forbid something to its members. The new instance has
/// most of them too, and the copy brings them.
async fn organisation_limits(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_organization";
    const DOMAINS: &str = "posthog_organizationdomain";
    let kept = |column, condition, reason| Look {
        severity: Severity::Info,
        ..rule(TABLE, column, condition, reason)
    };
    let list = [
        kept(
            "members_can_invite",
            "members_can_invite = false",
            "members may not invite others. This is kept",
        ),
        kept(
            "members_can_create_projects",
            "members_can_create_projects = false",
            "members may not make projects. This is kept",
        ),
        kept(
            "members_can_see_org_members",
            "members_can_see_org_members = false",
            "members may not see each other. This is kept: they see themselves, and who is \
             listed in a private project with them",
        ),
        kept(
            "allow_publicly_shared_resources",
            "allow_publicly_shared_resources = false",
            "public links are off. This is kept, and links that exist are copied as turned off",
        ),
        kept(
            "enforce_verified_domains",
            "enforce_verified_domains",
            "only addresses of verified domains may enter. This is kept, with these domains",
        ),
        Look {
            severity: Severity::Info,
            ..rule(
                DOMAINS,
                "jit_provisioning_enabled",
                "jit_provisioning_enabled",
                "domains whose people join by themselves with single sign-on. At the new instance \
                 they need an invite",
            )
        },
        rule(
            TABLE,
            "read_only_mcp_access",
            "read_only_mcp_access",
            "may only read through MCP. The new instance has no such switch: what MCP may do \
             there is up to the scopes of the API key. Give such keys no scopes that write",
        ),
        rule(
            TABLE,
            "is_active",
            "is_active = false",
            "are deactivated at the source. The new instance has no such state, so their members \
             could enter again. Remove these members first",
        ),
        Look {
            severity: Severity::Warning,
            ..rule(
                TABLE,
                "session_cookie_age",
                "session_cookie_age < 1209600",
                "end sessions sooner than the new instance, which ends them after 14 days without \
                 use and after 90 days in any case",
            )
        },
    ];
    look(ctx, section, &list).await?;
    member_keys(ctx, section).await?;
    outside_domains(ctx, section).await
}

/// Keys of members where only admins may use some. At the source the switch counts only with
/// a licence, so such keys can be in use today.
async fn member_keys(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const SWITCH: &str = "members_can_use_personal_api_keys";
    if !ctx.schema.has("posthog_organization", SWITCH) || !ctx.has_table("posthog_personalapikey") {
        return Ok(());
    }
    let sql = format!(
        "SELECT DISTINCT k.id::text FROM posthog_personalapikey k \
         JOIN posthog_organizationmembership m ON m.user_id = k.user_id AND m.level < 8 \
         JOIN posthog_organization o ON o.id = m.organization_id \
         WHERE o.{SWITCH} = false ORDER BY 1 LIMIT {MOST}"
    );
    let keys: Vec<(String,)> = ctx.pg("posthog_personalapikey", sql).all().await?;
    section.whole_list("API keys of members", &keys, MOST);
    let keys = Found::of(keys.iter().map(|key| &key.0));
    let reason = "belong to members of an organisation that lets only administrators use personal \
                  API keys. This is kept, so they are refused for that organisation, except for \
                  flags in server SDKs";
    section.warn("api keys", SWITCH, reason, keys);
    Ok(())
}

/// Who cannot enter because of `enforce_verified_domains`. The new instance has no other way
/// in for them, also not for an owner.
async fn outside_domains(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_organization";
    if !ctx.schema.has(TABLE, "enforce_verified_domains") {
        return Ok(());
    }
    let fits = if ctx.schema.has("posthog_organizationdomain", "verified_at") {
        "EXISTS (SELECT 1 FROM posthog_organizationdomain d WHERE d.organization_id = o.id \
         AND d.verified_at IS NOT NULL \
         AND lower(d.domain) = lower(substring(u.email FROM '[^@]*$')))"
    } else {
        "false"
    };
    let sql = format!(
        "SELECT o.id::text, u.id::bigint, m.level >= 8, {fits} FROM {TABLE} o \
         JOIN posthog_organizationmembership m ON m.organization_id = o.id \
         JOIN posthog_user u ON u.id = m.user_id \
         WHERE o.enforce_verified_domains AND u.is_active ORDER BY 1, 2 LIMIT {MOST}"
    );
    let rows: Vec<(String, i64, bool, bool)> = ctx.pg(TABLE, sql).all().await?;
    section.whole_list(
        "members of organisations with verified domains",
        &rows,
        MOST,
    );
    let outside = rows.iter().filter(|row| !row.3).map(|row| row.1);
    let outside: BTreeSet<i64> = outside.collect();
    let reason = "are in an organisation that only lets in addresses of its verified domains, and \
                  have another address. They cannot enter it, as at the source";
    section.warn("users", "", reason, Found::of(&outside));
    let all: BTreeSet<&String> = rows.iter().map(|row| &row.0).collect();
    let with_admin = rows.iter().filter(|row| row.2 && row.3);
    let with_admin: BTreeSet<&String> = with_admin.map(|row| &row.0).collect();
    let closed = Found::of(all.difference(&with_admin));
    let reason = "only lets in addresses of its verified domains, and no administrator has one. \
                  Nobody could change that at the new instance. Add a domain or turn it off";
    section.block("access", "enforce_verified_domains", reason, closed);
    Ok(())
}

pub async fn sign_in(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let users: Vec<(i64, String, bool, bool)> = ctx
        .pg(
            "posthog_user",
            format!(
                "SELECT id::bigint, password::text, is_active, \
                 count(*) OVER (PARTITION BY lower(email)) > 1 \
                 FROM posthog_user ORDER BY id LIMIT {MOST}"
            ),
        )
        .all()
        .await?;
    section.whole_list("users", &users, MOST);
    section.fact("users", users.len());
    let active = users.iter().filter(|user| user.2).count();
    section.fact("active users", active);
    let mut managers = None;
    if ctx.schema.has("posthog_user", "is_staff") {
        let count = ctx.count("posthog_user", "is_staff AND is_active").await?;
        section.fact(
            "active users who manage the whole server (staff)",
            count.rows,
        );
        managers = Some(count.rows);
    }
    if managers == Some(0) {
        let reason = "nobody who is active manages the whole server at the source (is_staff), so nobody \
                      will here. Name somebody after the copy: `analytics make-admin <email>`";
        section.warn("users", "staff", reason, 1);
    }
    let twins: Vec<i64> = users
        .iter()
        .filter(|user| user.3)
        .map(|user| user.0)
        .collect();
    if !twins.is_empty() {
        let reason = "have the same e-mail address apart from upper and lower case. The new \
                      instance allows only one of them: change or merge them first";
        section.block(
            "users",
            &format!("users {}", ids(&twins)),
            reason,
            Found::of(&twins),
        );
    }
    let mut formats: BTreeMap<Password, usize> = BTreeMap::new();
    for user in &users {
        *formats.entry(Password::of(&user.1)).or_default() += 1;
    }
    let rows = formats
        .iter()
        .map(|(format, count)| vec![json!(format.label()), json!(count)]);
    section.table("Passwords", &["format", "users"], rows.collect());
    let broken: Vec<i64> = users
        .iter()
        .filter(|user| user.2 && Password::of(&user.1) == Password::Unknown)
        .map(|user| user.0)
        .collect();
    if !broken.is_empty() {
        let reason = "have a password in an unknown format and need a password reset";
        section.warn(
            "users",
            &format!("users {}", ids(&broken)),
            reason,
            Found::of(&broken),
        );
    }

    let list = [Look {
        table: "posthog_user",
        column: "is_email_verified",
        condition: "is_active AND is_email_verified IS NULL",
        severity: Severity::Info,
        entity: "users",
        reason: "were never asked to confirm their address. They count as confirmed at the new \
                 instance",
    }];
    look(ctx, section, &list).await?;

    let only_passkey = only_passkey(ctx, section).await?;
    let mut users = users;
    for user in users
        .iter_mut()
        .filter(|user| only_passkey.contains(&user.0))
    {
        // The copy leaves it out.
        user.1 = "!".into();
    }
    let mut passkeys: BTreeSet<i64> = BTreeSet::new();
    if ctx.has_table("posthog_webauthncredential") {
        let verified = column(ctx, "posthog_webauthncredential", "verified", "true");
        let sql = format!(
            "SELECT DISTINCT user_id::bigint FROM posthog_webauthncredential WHERE {verified}"
        );
        let rows: Vec<(i64,)> = ctx.pg("posthog_webauthncredential", sql).all().await?;
        passkeys.extend(rows.into_iter().map(|row| row.0));
        section.fact("users with a passkey", passkeys.len());
        // The others are in the finding about users without a password.
        let others = users.iter().filter(|user| {
            let password = Password::of(&user.1);
            user.2 && !matches!(password, Password::Unusable | Password::Unknown)
        });
        let others = others.map(|user| user.0).filter(|id| passkeys.contains(id));
        let reason = "have a passkey. The new instance has none: they sign in with their password";
        section.warn("users", "passkeys", reason, Found::of(others));
    }
    let mut social: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    if ctx.has_table("social_auth_usersocialauth") {
        let sql = format!(
            "SELECT provider::text, user_id::bigint FROM social_auth_usersocialauth LIMIT {MOST}"
        );
        let rows: Vec<(String, i64)> = ctx.pg("social_auth_usersocialauth", sql).all().await?;
        section.whole_list("social logins", &rows, MOST);
        for (provider, user) in rows {
            social.entry(provider).or_default().insert(user);
        }
    }
    let rows = social
        .iter()
        .map(|(provider, users)| vec![json!(provider), json!(users.len())]);
    section.table("Social logins", &["provider", "users"], rows.collect());
    without_password(section, &users, &social, &passkeys);
    if ctx
        .schema
        .has("posthog_organizationdomain", "sso_enforcement")
    {
        let forced = "coalesce(sso_enforcement, '') <> ''";
        let forced = ctx.found("posthog_organizationdomain", forced).await?;
        let reason = "domains whose users must sign in with SSO. It is not enforced there, so a \
                      password would be enough. Make sure that these users have none, or accept it";
        section.block("access", "posthog_organizationdomain", reason, forced);
    }
    second_factor(ctx, section).await?;
    must_have_second_factor(ctx, section).await?;
    api_keys(ctx, section).await
}

/// Active users whose only way in is one that the new instance does not have.
fn without_password(
    section: &mut Section,
    users: &[(i64, String, bool, bool)],
    social: &BTreeMap<String, BTreeSet<i64>>,
    passkeys: &BTreeSet<i64>,
) {
    let locked: Vec<i64> = users
        .iter()
        .filter(|user| user.2)
        .filter(|user| {
            matches!(
                Password::of(&user.1),
                Password::Unusable | Password::Unknown
            )
        })
        .map(|user| user.0)
        .collect();
    if locked.is_empty() {
        return;
    }
    let mut ways: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for id in &locked {
        let mut found: Vec<&str> = social
            .iter()
            .filter(|(_, users)| users.contains(id))
            .map(|(provider, _)| provider.as_str())
            .collect();
        if passkeys.contains(id) {
            found.push("passkey");
        }
        if found.is_empty() {
            found.push("none found");
        }
        ways.entry(found.join(" + ")).or_default().push(*id);
    }
    let rows = ways
        .into_iter()
        .map(|(way, users)| vec![json!(way), json!(users.len()), json!(ids(users))]);
    let columns = ["signs in today with", "users", "ids"];
    section.table("Active users without a password", &columns, rows.collect());
    let reason = "have no password that works at the new instance, and it has no social login, \
                  SAML or passkeys: they are locked out until they set one. They choose a password with 'Forgot password?' if the new \
                  instance can send mail. Without mail an administrator makes a link for each: at \
                  Members and invites, or with `analytics reset-password <email>`";
    let item = format!("users {}", ids(&locked));
    section.warn("users", &item, reason, Found::of(&locked));
    // All of them: the lists above are cut.
    section.fact("users who need a link to set a password", locked);
}

async fn second_factor(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    if ctx.has_table("otp_totp_totpdevice") {
        let confirmed = ctx.count("otp_totp_totpdevice", "confirmed").await?;
        section.fact("second factors", confirmed);
        let open = ctx
            .count("otp_totp_totpdevice", "NOT confirmed")
            .await?
            .rows;
        section.skip("second factors", "never confirmed", open);
        let odd = "confirmed AND (step <> 30 OR digits <> 6 OR t0 <> 0)";
        if ctx.schema.has("otp_totp_totpdevice", "digits") {
            let odd = ctx.found("otp_totp_totpdevice", odd).await?;
            let reason = "second factors with unusual settings, which the new instance does not know. Their \
                 codes would be refused: let these users set up theirs again first";
            section.block("users", "otp_totp_totpdevice", reason, odd);
        }
        if ctx.schema.has("otp_totp_totpdevice", "drift") {
            // The new instance has no column for it and allows one step to each side.
            let users: Vec<(i64,)> = ctx
                .pg(
                    "otp_totp_totpdevice",
                    format!(
                        "SELECT DISTINCT user_id::bigint FROM otp_totp_totpdevice \
                         WHERE confirmed AND abs(drift::int) > 1 ORDER BY 1 LIMIT {MOST}"
                    ),
                )
                .all()
                .await?;
            section.whole_list("users with a clock that is off", &users, MOST);
            let users: Vec<i64> = users.into_iter().map(|row| row.0).collect();
            if !users.is_empty() {
                let reason = "have a second factor whose clock is off by more than 30 seconds. \
                              The new instance does not know by how much, so their codes may be \
                              refused: they may need a backup code, or must set their clock";
                let item = format!("users {}", ids(&users));
                section.warn("users", &item, reason, Found::of(&users));
            }
        }
        let several = ctx
            .pg(
                "otp_totp_totpdevice",
                "SELECT count(*) FROM (SELECT user_id FROM otp_totp_totpdevice WHERE confirmed \
                 GROUP BY user_id HAVING count(*) > 1) t",
            )
            .scalar::<i64>()
            .await?;
        let reason = "users with more than one second factor. The new instance keeps one";
        section.warn("users", "otp_totp_totpdevice", reason, several);
    }
    Ok(())
}

/// People whose second factor is a passkey, and who have no device for codes.
async fn only_passkey(ctx: &Ctx<'_>, section: &mut Section) -> Result<BTreeSet<i64>, CheckError> {
    const PASSKEYS: &str = "posthog_webauthncredential";
    if !ctx.has_table(PASSKEYS) || !ctx.schema.has("posthog_user", "passkeys_enabled_for_2fa") {
        return Ok(BTreeSet::new());
    }
    let has_device = if ctx.has_table("otp_totp_totpdevice") {
        "EXISTS (SELECT 1 FROM otp_totp_totpdevice d WHERE d.user_id = u.id AND d.confirmed)"
    } else {
        "false"
    };
    let verified = column(ctx, PASSKEYS, "verified", "true");
    let sql = format!(
        "SELECT u.id::bigint FROM posthog_user u WHERE u.is_active AND u.passkeys_enabled_for_2fa \
         AND EXISTS (SELECT 1 FROM {PASSKEYS} WHERE user_id = u.id AND {verified}) \
         AND NOT {has_device} ORDER BY 1 LIMIT {MOST}"
    );
    let users: Vec<(i64,)> = ctx.pg("posthog_user", sql).all().await?;
    section.whole_list("users with only a passkey as second factor", &users, MOST);
    let users: BTreeSet<i64> = users.into_iter().map(|row| row.0).collect();
    if !users.is_empty() {
        let reason = "have a passkey as their only second factor, which does not work at the new \
                      instance. The copy leaves out their password, so that it is not enough \
                      alone: they need a link to set a new one, and then set up an authenticator \
                      app. Whoever sets up such an app at PostHog before the move keeps the password";
        let item = format!("users {}", ids(users.iter()));
        section.warn("users", &item, reason, Found::of(&users));
    }
    Ok(users)
}

/// The new instance knows `enforce_2fa` too. It counts only a confirmed device for codes,
/// and refuses everything of the organisation to a member without one.
async fn must_have_second_factor(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_organization";
    if !ctx.schema.has(TABLE, "enforce_2fa") {
        return Ok(());
    }
    let forced = ctx.count(TABLE, "enforce_2fa").await?;
    section.fact("organisations that need a second factor", forced);
    let has_device = if ctx.has_table("otp_totp_totpdevice") {
        "EXISTS (SELECT 1 FROM otp_totp_totpdevice d WHERE d.user_id = u.id AND d.confirmed)"
    } else {
        "false"
    };
    let sql = format!(
        "SELECT DISTINCT u.id::bigint FROM posthog_user u \
         JOIN posthog_organizationmembership m ON m.user_id = u.id \
         JOIN {TABLE} o ON o.id = m.organization_id \
         WHERE u.is_active AND o.enforce_2fa AND NOT {has_device} ORDER BY 1 LIMIT {MOST}"
    );
    let users: Vec<(i64,)> = ctx.pg("posthog_user", sql).all().await?;
    section.whole_list("users without a second factor", &users, MOST);
    let users: Vec<i64> = users.into_iter().map(|row| row.0).collect();
    if !users.is_empty() {
        let reason = "are in an organisation that requires a second factor, and have no confirmed \
                      device for codes. The new instance refuses them that organisation until \
                      they set one up. A passkey does not count";
        section.warn(
            "users",
            &format!("users {}", ids(&users)),
            reason,
            Found::of(&users),
        );
    }
    Ok(())
}

/// Objects of scopes at the new instance (`accounts/keys.rs` of the server). A key is
/// refused for anything else.
const SCOPE_OBJECTS: &[&str] = &[
    "action",
    "activity_log",
    "alert",
    "annotation",
    "batch_export",
    "cohort",
    "comment",
    "dashboard",
    "dashboard_template",
    "early_access_feature",
    "error_tracking",
    "event_definition",
    "experiment",
    "export",
    "feature_flag",
    "group",
    "heatmap",
    "hog_function",
    "ingestion_warning",
    "insight",
    "insight_variable",
    "llm_analytics",
    "llm_prompt",
    "logs",
    "notebook",
    "organization",
    "organization_member",
    "person",
    "project",
    "property_definition",
    "query",
    "session_recording",
    "session_recording_playlist",
    "sharing_configuration",
    "subscription",
    "survey",
    "tracing",
    "user",
];

fn is_known_scope(scope: &str) -> bool {
    scope == "*"
        || scope.split_once(':').is_some_and(|(object, action)| {
            SCOPE_OBJECTS.contains(&object) && matches!(action, "read" | "write")
        })
}

fn unknown_scopes(section: &mut Section, entity: &str, scopes: &BTreeMap<String, Vec<String>>) {
    for (scope, keys) in scopes.iter().filter(|(scope, _)| !is_known_scope(scope)) {
        let reason = "keys with a scope that the new instance does not know. They are refused for \
                      it";
        section.warn(entity, scope, reason, Found::of(keys));
    }
}

async fn api_keys(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_personalapikey";
    if !ctx.has_table(TABLE) {
        return Ok(());
    }
    let secure = column(ctx, TABLE, "secure_value", "NULL");
    let plain = column(ctx, TABLE, "value", "NULL");
    let scopes = if ctx.schema.has(TABLE, "scopes") {
        "k.scopes::text[]"
    } else {
        "NULL::text[]"
    };
    for name in ["scoped_teams", "scoped_organizations"] {
        if ctx.schema.has(TABLE, name) {
            let empty = format!("cardinality({name}) = 0");
            let empty = ctx.found(TABLE, &empty).await?;
            let reason = "an empty list means no limit at the source. It is copied as no list, \
                          since an empty one allows nothing at the new instance";
            section.info("api keys", name, reason, empty);
        }
    }
    let sql = format!(
        "SELECT k.id::text, k.{secure}::text, k.{plain}::text IS NOT NULL, \
         coalesce((SELECT u.is_active FROM posthog_user u WHERE u.id = k.user_id), false), \
         {scopes} FROM {TABLE} k ORDER BY k.id LIMIT {MOST}"
    )
    .replace("k.NULL", "NULL");
    type Key = (String, Option<String>, bool, bool, Option<Vec<String>>);
    let keys: Vec<Key> = ctx.pg(TABLE, sql).all().await?;
    section.whole_list("personal API keys", &keys, MOST);
    let mut formats: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut lost, mut full, mut inactive) = (Vec::new(), Vec::new(), Vec::new());
    let mut scopes_used: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, stored, plain, active, scopes) in keys {
        let format = match stored.as_deref().map(ApiKey::of) {
            Some(ApiKey::Unknown) | None if plain => "plain text",
            Some(format) => format.label(),
            None => "empty",
        };
        *formats.entry(format).or_default() += 1;
        if matches!(format, "empty" | "unknown format") {
            lost.push(id.clone());
        }
        if !active {
            inactive.push(id.clone());
        }
        let scopes = scopes.unwrap_or_default();
        if scopes.is_empty() || scopes.iter().any(|scope| scope == "*") {
            full.push(id.clone());
        }
        for scope in scopes {
            scopes_used.entry(scope).or_default().push(id.clone());
        }
    }
    let rows = formats
        .iter()
        .map(|(format, count)| vec![json!(format), json!(count)]);
    section.table("Personal API keys", &["format", "keys"], rows.collect());
    if !lost.is_empty() {
        let reason = "API keys in an unknown format. They stop working and must be made again";
        section.warn("api keys", "", reason, Found::of(lost));
    }
    let reason = "API keys with full access, also those from before there were scopes";
    section.info("api keys", "", reason, Found::of(full));
    let reason = "API keys of users who are not active. They do not work, there or here";
    section.info("api keys", "", reason, Found::of(inactive));
    unknown_scopes(section, "api keys", &scopes_used);
    let rows = scopes_used
        .into_iter()
        .map(|(scope, keys)| vec![Value::from(scope), json!(keys.len())]);
    section.table("Scopes of API keys", &["scope", "keys"], rows.collect());
    const PROJECT: &str = "posthog_projectsecretapikey";
    if ctx.schema.has(PROJECT, "scopes") {
        let sql =
            format!("SELECT id::text, scopes::text[] FROM {PROJECT} ORDER BY id LIMIT {MOST}");
        let keys: Vec<(String, Option<Vec<String>>)> = ctx.pg(PROJECT, sql).all().await?;
        section.whole_list("secret keys of projects", &keys, MOST);
        let mut scopes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (id, list) in keys {
            for scope in list.unwrap_or_default() {
                scopes.entry(scope).or_default().push(id.clone());
            }
        }
        unknown_scopes(section, "secret keys of projects", &scopes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(id: i64, project: i64, most_specific: bool) -> Team {
        Team {
            id,
            project,
            organisation: "o".into(),
            most_specific,
        }
    }

    fn member(id: &str, user: i64, level: i64) -> Member {
        Member {
            id: id.into(),
            organisation: "o".into(),
            user,
            level,
        }
    }

    fn rule(team: i64, level: &str, member: Option<&str>, role: Option<&str>) -> Rule {
        Rule {
            id: "x".into(),
            team,
            stored: team,
            resource: "project".into(),
            resource_id: Some(team.to_string()),
            level: level.into(),
            member: member.map(Into::into),
            role: role.map(Into::into),
        }
    }

    #[test]
    fn finds_members_who_would_see_more() {
        let members = [member("m1", 1, 1), member("m2", 2, 1), member("m3", 3, 8)];
        let roles = BTreeSet::from([("r".to_owned(), "m2".to_owned())]);
        let rules = [
            rule(2, "none", None, None),
            rule(2, "member", None, Some("r")),
        ];
        // Two environments of one project: 2 is closed, 1 is open.
        let together = [team(1, 1, false), team(2, 1, false)];
        assert_eq!(widened(&together, &members, &roles, &rules), [(2, 1)]);
        // As projects of their own they can be private.
        let apart = [team(1, 1, false), team(2, 2, false)];
        assert_eq!(widened(&apart, &members, &roles, &rules), []);
    }

    #[test]
    fn overlapping_rules_follow_the_setting_of_the_organisation() {
        let who = member("m", 1, 1);
        let rules = [
            rule(1, "admin", None, None),
            rule(1, "none", Some("m"), None),
        ];
        let roles = BTreeSet::new();
        let access = |specific| source_access(&team(1, 1, specific), &who, &roles, &rules);
        assert_eq!(access(false), ProjectAccess::Admin);
        assert_eq!(access(true), ProjectAccess::None);
        // An unknown level never counts as access.
        let rules = [rule(1, "owner of all", None, None)];
        let level = source_access(&team(1, 1, false), &who, &roles, &rules);
        assert_eq!(level, ProjectAccess::None);
    }
}
