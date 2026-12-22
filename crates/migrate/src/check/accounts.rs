//! Projects, who may see what, and who can still sign in.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::{CheckError, Ctx, answer};
use crate::hashes::{ApiKey, Password};
use crate::report::Section;

fn many(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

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
            .count("posthog_organization", "is_pending_deletion")
            .await?
            .rows;
        let reason = "is being deleted at the source and is not copied";
        section.warn("organisations", "", reason, leaving);
        section.skip("organisations", "being deleted at the source", leaving);
    }
    let has = |name: &str, instead: &str| column(ctx, "posthog_team", name, instead);
    let sql = format!(
        "SELECT id::bigint, {}::bigint, {}::text, {}, {}::text, left(api_token, 4) = 'phc_', \
         {} IS NOT NULL OR {} IS NOT NULL FROM posthog_team ORDER BY id LIMIT 10000",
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
            many(teams.len()),
        );
        section.fact(format!("environments of project {project}"), teams.clone());
    }
    let old = teams.iter().filter(|team| !team.5).count();
    let reason = "old project tokens without prefix. They are copied as they are";
    section.info("projects", "", reason, many(old));
    let plain = teams.iter().filter(|team| team.6).count();
    let reason = "secret project tokens in plain text. Only their hash is copied";
    section.info("projects", "", reason, many(plain));
    let anonymous: Vec<i64> = teams.iter().filter(|team| team.3).map(|t| t.0).collect();
    if !anonymous.is_empty() {
        let reason =
            "remove client addresses. Keep this setting equal on both sides while mirroring";
        section.info(
            "projects",
            &format!("environments {}", ids(&anonymous)),
            reason,
            many(anonymous.len()),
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
            many(dropping.len()),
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

/// Whether person properties in filters are those of today or of the event. 3.5.
async fn modes(
    ctx: &Ctx<'_>,
    section: &mut Section,
    teams: &[(i64, Option<String>)],
) -> Result<(), CheckError> {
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
    let default = if on("PERSON_ON_EVENTS_V2_OVERRIDE") || on("PERSON_ON_EVENTS_V2_ENABLED") {
        "person_id_override_properties_on_events"
    } else if on("PERSON_ON_EVENTS_OVERRIDE") || on("PERSON_ON_EVENTS_ENABLED") {
        "person_id_no_override_properties_on_events"
    } else {
        "person_id_override_properties_joined"
    };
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
                section.block(
                    "projects",
                    &item,
                    "has an unknown mode for person properties",
                    1,
                );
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
struct Rule {
    team: i64,
    resource: String,
    resource_id: Option<String>,
    level: String,
    member: Option<String>,
    role: Option<String>,
}

/// A member of an organisation, without name or address.
#[derive(Debug, Clone)]
struct Member {
    id: String,
    organisation: String,
    user: i64,
    level: i64,
}

#[derive(Debug, Clone)]
struct Team {
    id: i64,
    project: i64,
    organisation: String,
    /// The most specific rule wins, not the highest level.
    most_specific: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ProjectAccess {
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
fn source_access(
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

/// Access rules that the new instance cannot express. It has the levels of an
/// organisation and private projects. Leaving out a rule would widen access without
/// anybody noticing, so each kind stops the migration.
pub async fn access(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let unknown = "level NOT IN (1, 8, 15)";
    let unknown = ctx
        .count("posthog_organizationmembership", unknown)
        .await?
        .rows;
    section.block("access", "", "memberships with an unknown level", unknown);

    let mut rules = Vec::new();
    if ctx.has_table("ee_accesscontrol") {
        type Row = (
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
                "SELECT team_id::bigint, resource::text, resource_id::text, access_level::text, \
                 organization_member_id::text, role_id::text FROM ee_accesscontrol \
                 ORDER BY id LIMIT 100000",
            )
            .all()
            .await?;
        rules = rows
            .into_iter()
            .map(|(team, resource, resource_id, level, member, role)| Rule {
                team,
                resource,
                resource_id,
                level,
                member,
                role,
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
         false) FROM posthog_team t ORDER BY t.id LIMIT 10000"
    );
    let teams: Vec<(i64, i64, String, bool)> = ctx.pg("posthog_team", sql).all().await?;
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
            "SELECT m.id::text, m.organization_id::text, m.user_id::bigint, m.level::bigint \
             FROM posthog_organizationmembership m ORDER BY m.id LIMIT 100000",
        )
        .all()
        .await?;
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
        let sql = "SELECT r.role_id::text, coalesce(r.organization_member_id::text, \
             (SELECT m.id::text FROM posthog_organizationmembership m, ee_role e \
              WHERE e.id = r.role_id AND m.organization_id = e.organization_id \
              AND m.user_id = r.user_id)) FROM ee_rolemembership r LIMIT 100000";
        let sql = if ctx
            .schema
            .has("ee_rolemembership", "organization_member_id")
        {
            sql.to_owned()
        } else {
            sql.replace("r.organization_member_id::text", "NULL")
        };
        let rows: Vec<(String, Option<String>)> = ctx.pg("ee_rolemembership", sql).all().await?;
        roles.extend(
            rows.into_iter()
                .filter_map(|(role, member)| Some((role, member?))),
        );
        section.info("access", "", "members with a role", many(roles.len()));
    }
    judge_rules(section, &rules);
    let wider = widened(&teams, &members, &roles, &rules);
    let mut by_team: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (team, user) in wider {
        by_team.entry(team).or_default().push(user);
    }
    for (team, users) in &by_team {
        let reason = "is closed to members who may use another environment of the same project. \
                      The new instance has one member list per project, so they would see it";
        section.block(
            "access",
            &format!("environment {team}"),
            reason,
            many(users.len()),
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
            many(closed.len()),
        );
    }
    old_rules(ctx, section).await?;
    organisation_limits(ctx, section).await
}

fn judge_rules(section: &mut Section, rules: &[Rule]) {
    for rule in rules {
        if rule.resource == "project" {
            if project_level(&rule.level).is_none() {
                let item = format!("project, level {}", rule.level);
                section.block("access", &item, "unknown access level", 1);
            }
            if rule.role.is_some() {
                let reason = "roles give access to projects. The new instance has no roles: their \
                              members of today would be copied, and later changes to a role have no effect";
                section.block("access", &format!("environment {}", rule.team), reason, 1);
            }
            if rule.member.is_some() && rule.level == "none" {
                let reason = "single members are shut out of a project. The new instance can only \
                              list who may enter";
                section.block("access", &format!("environment {}", rule.team), reason, 1);
            }
            continue;
        }
        let whole = if rule.resource_id.is_some() {
            "single "
        } else {
            "all "
        };
        let item = format!("{whole}{}, {}", rule.resource, rule.level);
        match rule.level.as_str() {
            // What every member of a project may do at the new instance anyway.
            "editor" | "manager" => {
                let reason =
                    "rules that give more than the default. Everybody may edit there anyway";
                section.info("access", &item, reason, 1);
            }
            "none" | "viewer" => {
                let reason = "rules that keep people from seeing or changing something. The new \
                              instance has no such rules, so access would widen";
                section.block("access", &item, reason, 1);
            }
            _ => section.block("access", &item, "unknown access level", 1),
        }
    }
}

/// Older ways to limit access, and rules for single properties. If any of them holds
/// rows, a person has to look at it.
async fn old_rules(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    for (table, condition, what) in [
        (
            "ee_explicitteammembership",
            "true",
            "members of private projects, old form",
        ),
        (
            "ee_dashboardprivilege",
            "true",
            "rights on single dashboards, old form",
        ),
        (
            "ee_featureflagroleaccess",
            "true",
            "rights of roles on flags, old form",
        ),
        (
            "ee_organizationresourceaccess",
            "access_level < 37",
            "limits for flags and other resources, old form",
        ),
        (
            "access_control_propertyaccesscontrol",
            "true",
            "properties hidden from some people",
        ),
        (
            "posthog_dashboard",
            "NOT deleted AND restriction_level > 21",
            "dashboards that only some may edit, old form",
        ),
        (
            "posthog_team",
            "access_control",
            "private projects, old form",
        ),
    ] {
        let exists = match table {
            "posthog_dashboard" => ctx.schema.has(table, "restriction_level"),
            "posthog_team" => ctx.schema.has(table, "access_control"),
            _ => ctx.has_table(table),
        };
        if exists {
            let rows = answer(section, table, ctx.count(table, condition).await)?;
            let reason =
                format!("{what}. The new instance has no such rules, so access could widen");
            section.block("access", table, &reason, rows.map_or(0, |count| count.rows));
        }
    }
    Ok(())
}

/// Switches of an organisation that forbid something to its members.
async fn organisation_limits(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_organization";
    for (column, condition, what) in [
        (
            "members_can_invite",
            "members_can_invite = false",
            "members may not invite others",
        ),
        (
            "members_can_create_projects",
            "members_can_create_projects = false",
            "members may not make projects",
        ),
        (
            "members_can_use_personal_api_keys",
            "members_can_use_personal_api_keys = false",
            "members may not use personal API keys",
        ),
        (
            "members_can_see_org_members",
            "members_can_see_org_members = false",
            "members may not see each other",
        ),
        (
            "allow_publicly_shared_resources",
            "allow_publicly_shared_resources = false",
            "public links are off",
        ),
        (
            "enforce_verified_domains",
            "enforce_verified_domains",
            "only addresses of verified domains may join",
        ),
    ] {
        if ctx.schema.has(TABLE, column) {
            let count = ctx.count(TABLE, condition).await?.rows;
            let reason = format!("{what}. The new instance has no such switch");
            section.block("access", TABLE, &reason, count);
        }
    }
    Ok(())
}

pub async fn sign_in(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let users: Vec<(i64, String, bool, bool)> = ctx
        .pg(
            "posthog_user",
            "SELECT id::bigint, password::text, is_active, \
             count(*) OVER (PARTITION BY lower(email)) > 1 \
             FROM posthog_user ORDER BY id LIMIT 100000",
        )
        .all()
        .await?;
    section.fact("users", users.len());
    let active = users.iter().filter(|user| user.2).count();
    section.fact("active users", active);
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
            many(twins.len()),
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
            many(broken.len()),
        );
    }

    let host = |url: &Option<String>| {
        let rest = url.as_deref()?.split_once("://")?.1;
        let host = rest.split(['/', ':']).next()?;
        Some(host.to_ascii_lowercase())
    };
    let old_host = host(&ctx.config.source_site_url);
    let new_host = host(
        &ctx.config
            .target
            .as_ref()
            .map(|target| target.public_url.clone()),
    );
    let same_host = match (&old_host, &new_host) {
        (Some(old), Some(new)) => Some(old == new),
        _ => None,
    };
    let mut passkeys: BTreeSet<i64> = BTreeSet::new();
    if ctx.has_table("posthog_webauthncredential") {
        let verified = column(ctx, "posthog_webauthncredential", "verified", "true");
        let sql = format!(
            "SELECT DISTINCT user_id::bigint FROM posthog_webauthncredential WHERE {verified}"
        );
        let rows: Vec<(i64,)> = ctx.pg("posthog_webauthncredential", sql).all().await?;
        passkeys.extend(rows.into_iter().map(|row| row.0));
        section.fact("users with a passkey", passkeys.len());
        match same_host {
            Some(true) => {}
            Some(false) => {
                let reason =
                    "passkeys do not work under another host name; these users must add a new one";
                section.warn("users", "", reason, many(passkeys.len()));
            }
            None => {
                let reason = "passkeys work only if the host name stays the same. Set PUBLIC_URL \
                              and the source's SITE_URL to check it";
                section.warn("users", "", reason, many(passkeys.len()));
            }
        }
    }
    let mut social: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    if ctx.has_table("social_auth_usersocialauth") {
        let sql =
            "SELECT provider::text, user_id::bigint FROM social_auth_usersocialauth LIMIT 100000";
        let rows: Vec<(String, i64)> = ctx.pg("social_auth_usersocialauth", sql).all().await?;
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
        let forced = ctx.count("posthog_organizationdomain", forced).await?.rows;
        let reason = "domains whose users must sign in with SSO. It is not enforced there, so a \
                      password would be enough";
        section.block("access", "posthog_organizationdomain", reason, forced);
    }
    second_factor(ctx, section).await?;
    api_keys(ctx, section).await
}

/// Active users whose only way in is one that the new instance does not have yet.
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
                  SAML or passkeys yet. Each of them needs a link to set a password";
    let item = format!("users {}", ids(&locked));
    section.warn("users", &item, reason, many(locked.len()));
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
            let odd = ctx.count("otp_totp_totpdevice", odd).await?.rows;
            let reason =
                "second factors with unusual settings, which the new instance does not know";
            section.block("users", "otp_totp_totpdevice", reason, odd);
        }
        if ctx.schema.has("otp_totp_totpdevice", "drift") {
            // The new instance has no column for it and allows one step to each side.
            let users: Vec<(i64,)> = ctx
                .pg(
                    "otp_totp_totpdevice",
                    "SELECT DISTINCT user_id::bigint FROM otp_totp_totpdevice \
                     WHERE confirmed AND abs(drift::int) > 1 ORDER BY 1 LIMIT 100000",
                )
                .all()
                .await?;
            let users: Vec<i64> = users.into_iter().map(|row| row.0).collect();
            if !users.is_empty() {
                let reason = "have a second factor whose clock is off by more than 30 seconds. \
                              The new instance does not know by how much, so their codes may be \
                              refused: they may need a backup code, or must set their clock";
                let item = format!("users {}", ids(&users));
                section.warn("users", &item, reason, many(users.len()));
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
            let empty = ctx.count(TABLE, &empty).await?.rows;
            let reason = "an empty list means no limit at the source. It is copied as no list, \
                          since an empty one allows nothing at the new instance";
            section.info("api keys", name, reason, empty);
        }
    }
    let sql = format!(
        "SELECT k.id::text, k.{secure}::text, k.{plain}::text IS NOT NULL, \
         coalesce((SELECT u.is_active FROM posthog_user u WHERE u.id = k.user_id), false), \
         {scopes} FROM {TABLE} k ORDER BY k.id LIMIT 100000"
    )
    .replace("k.NULL", "NULL");
    type Key = (String, Option<String>, bool, bool, Option<Vec<String>>);
    let keys: Vec<Key> = ctx.pg(TABLE, sql).all().await?;
    let mut formats: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut lost, mut full, mut inactive) = (Vec::new(), 0, 0);
    let mut scopes_used: BTreeMap<String, usize> = BTreeMap::new();
    for (id, stored, plain, active, scopes) in keys {
        let format = match stored.as_deref().map(ApiKey::of) {
            Some(ApiKey::Unknown) | None if plain => "plain text",
            Some(format) => format.label(),
            None => "empty",
        };
        *formats.entry(format).or_default() += 1;
        if matches!(format, "empty" | "unknown format") {
            lost.push(id);
        }
        inactive += i64::from(!active);
        let scopes = scopes.unwrap_or_default();
        if scopes.is_empty() || scopes.iter().any(|scope| scope == "*") {
            full += 1;
        }
        for scope in scopes {
            *scopes_used.entry(scope).or_default() += 1;
        }
    }
    let rows = formats
        .iter()
        .map(|(format, count)| vec![json!(format), json!(count)]);
    section.table("Personal API keys", &["format", "keys"], rows.collect());
    if !lost.is_empty() {
        let reason = "API keys in an unknown format. They stop working and must be made again";
        section.warn("api keys", "", reason, many(lost.len()));
    }
    let reason = "API keys with full access, also those from before there were scopes";
    section.info("api keys", "", reason, full);
    let reason = "API keys of users who are not active. They do not work, there or here";
    section.info("api keys", "", reason, inactive);
    let rows = scopes_used
        .into_iter()
        .map(|(scope, count)| vec![Value::from(scope), json!(count)]);
    section.table("Scopes of API keys", &["scope", "keys"], rows.collect());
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
            team,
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
