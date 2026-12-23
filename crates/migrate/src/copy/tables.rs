//! Which table goes where, and how a row changes on the way. `docs/compat/migration` has
//! the reasons.

use std::collections::{BTreeMap, BTreeSet};

use app_core::event_filter::{self, EventFilter};
use chrono::Duration;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::env::Env;
use super::row::{Old, bytes, hex, plain, sha256};
use super::write::{Gone, Need, Notes, PLAIN, Ref, Row, Target, Todo};
use crate::convert::{
    CohortRow, Conversion, FlagRow, Outcome, cohort_columns, convert_action, convert_cohort,
    convert_dashboard_filters, convert_flag, convert_insight, convert_tile_overrides,
};
use crate::crypto::Opened;
use crate::progress::Severity::{Blocker, Info, Warning};
use crate::schema::KNOWN;

/// Rows of another table that belong to a row, found by one of its columns.
pub struct Side {
    pub table: &'static str,
    pub column: &'static str,
    /// Column of the row.
    pub from: &'static str,
}

pub const fn side(table: &'static str, column: &'static str, from: &'static str) -> Side {
    Side {
        table,
        column,
        from,
    }
}

/// What a row is made with.
pub struct Cx<'a> {
    pub env: &'a Env,
    /// For each side the rows by the value of its column.
    pub sides: &'a [BTreeMap<String, Vec<Old>>],
    pub list: &'static [Side],
    pub notes: &'a mut Notes,
}

pub struct Spec {
    pub source: &'static str,
    pub sides: &'static [Side],
    /// Rows for the target. None: left out, which the notes explain if it is a loss.
    pub make: fn(&mut Cx<'_>, &Old) -> Vec<Row>,
    pub target: Target,
}

impl Cx<'_> {
    pub fn side(&self, table: &str, column: &str, old: &Old) -> &[Old] {
        let found = self
            .list
            .iter()
            .position(|side| side.table == table && side.column == column);
        let rows = found.and_then(|n| self.sides[n].get(&plain(old.get(self.list[n].from))));
        rows.map_or(&[], Vec::as_slice)
    }

    /// Leaves something to people, with its name.
    pub fn todo(&mut self, old: &Old, name: &str, detail: &str, todo: &'static str) {
        let name = if name.is_empty() { "Untitled" } else { name };
        self.notes.todo(Todo {
            id: old.id("id"),
            team: old.number("team_id"),
            name: name.to_owned(),
            detail: detail.to_owned(),
            todo,
        });
    }

    pub fn project(&self, old: &Old) -> Value {
        let own = old.number("project_id");
        let team = || self.env.teams.get(&old.number("team_id")?);
        json!(own.or_else(|| team().map(|team| team.project)))
    }

    /// Names of the tags, sorted. The link is in a column for the kind of thing, or in
    /// the later form with a content type.
    pub fn tags(&self, old: &Old, column: &str, generic: &str, model: &str) -> Value {
        const TABLE: &str = "posthog_taggeditem";
        let direct = self.side(TABLE, column, old).iter();
        let typed = self.side(TABLE, generic, old).iter().filter(|item| {
            let kind = item.number("content_type_id");
            kind.is_some_and(|kind| {
                self.env
                    .content_types
                    .get(&kind)
                    .is_some_and(|m| m == model)
            })
        });
        let mut tags: Vec<&str> = direct
            .chain(typed)
            .filter_map(|item| self.env.tags.get(item.text("tag_id")?))
            .map(String::as_str)
            .collect();
        tags.sort_unstable();
        tags.dedup();
        json!(tags)
    }

    /// Says when something could not be converted as a whole.
    pub fn converted(&mut self, id: &str, conversion: Conversion) -> Value {
        match conversion.outcome {
            Outcome::Ready => {}
            Outcome::KeptOnly => {
                let reason = "hold something that the new instance does not support. They are kept, \
                              but do not work as before";
                self.notes.add(Warning, "", reason, id);
            }
            Outcome::Failed => {
                let reason = "could not be converted, and are stored as they were";
                self.notes.add(Warning, "", reason, id);
            }
        }
        conversion.value
    }
}

pub fn one(row: Value) -> Vec<Row> {
    match row {
        Value::Object(row) => vec![row],
        _ => Vec::new(),
    }
}

pub fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::String(text) => text.is_empty(),
        _ => false,
    }
}

pub fn given(value: &Value) -> Option<&Value> {
    Some(value).filter(|value| !value.is_null())
}

/// Lists of an older version can hold nulls.
pub fn texts(old: &Old, name: &str) -> Value {
    let list = old.list(name).iter().filter(|value| value.is_string());
    json!(list.collect::<Vec<_>>())
}

pub const ORGANISATION: Ref = Ref {
    column: "organization_id",
    table: "organizations",
    to: ("id", "uuid"),
    need: Need::Always,
};
pub const PROJECT: Ref = Ref {
    column: "project_id",
    table: "projects",
    to: ("id", "bigint"),
    need: Need::Always,
};
pub const TEAM: Ref = Ref {
    column: "team_id",
    table: "teams",
    to: ("id", "bigint"),
    need: Need::Always,
};
pub const USER: Ref = Ref {
    column: "user_id",
    table: "users",
    to: ("id", "bigint"),
    need: Need::Always,
};
pub const AUTHOR: Ref = Ref {
    column: "created_by",
    table: "users",
    to: ("id", "bigint"),
    need: Need::Never,
};
pub const DASHBOARD: Ref = Ref {
    column: "dashboard_id",
    table: "dashboards",
    to: ("id", "bigint"),
    need: Need::IfGiven,
};
pub const INSIGHT: Ref = Ref {
    column: "insight_id",
    table: "insights",
    to: ("id", "bigint"),
    need: Need::IfGiven,
};

/// Before the access lists, which need projects and members.
pub const ACCOUNTS: &[Spec] = &[
    Spec {
        source: "posthog_organization",
        sides: &[side(DOMAINS, "organization_id", "id")],
        make: organisation,
        target: Target {
            entity: "organizations",
            table: "organizations",
            gone: Gone::Tell,
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_user",
        sides: &[
            side(DEVICES, "user_id", "id"),
            side(PASSKEYS, "user_id", "id"),
        ],
        make: user,
        target: Target {
            entity: "users",
            table: "users",
            gone: Gone::Tell,
            quiet: &["password_hash", "second_factor_due", "settings"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_organizationmembership",
        sides: &[],
        make: member,
        target: Target {
            entity: "organization_members",
            table: "organization_members",
            refs: &[ORGANISATION, USER],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_project",
        sides: &[],
        make: project,
        target: Target {
            entity: "projects",
            table: "projects",
            refs: &[ORGANISATION],
            gone: Gone::Tell,
            ..PLAIN
        },
    },
];

/// After the access lists.
pub const THINGS: &[Spec] = &[
    Spec {
        source: "posthog_team",
        sides: &[side(FILTERS, "team_id", "id")],
        make: team,
        target: Target {
            entity: "teams",
            table: "teams",
            refs: &[PROJECT],
            gone: Gone::Tell,
            quiet: &["ingested_event"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_user",
        sides: &[],
        make: last_place,
        target: Target {
            entity: "user_places",
            table: "users",
            refs: &[
                Ref {
                    column: "id",
                    ..USER
                },
                Ref {
                    column: "last_organization_id",
                    need: Need::Never,
                    ..ORGANISATION
                },
                Ref {
                    column: "last_team_id",
                    need: Need::Never,
                    ..TEAM
                },
            ],
            gone: Gone::Ignore,
            adopt: true,
            quiet: &["last_organization_id", "last_team_id"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_organizationinvite",
        sides: &[],
        make: invite,
        target: Target {
            entity: "organization_invites",
            table: "organization_invites",
            refs: &[ORGANISATION, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "otp_totp_totpdevice",
        sides: &[],
        make: second_factor,
        target: Target {
            entity: "totp_devices",
            table: "totp_devices",
            key: &["user_id"],
            refs: &[USER],
            quiet: &["last_step"],
            ..PLAIN
        },
    },
    Spec {
        source: "otp_static_statictoken",
        sides: &[side("otp_static_staticdevice", "id", "device_id")],
        make: backup_code,
        target: Target {
            entity: "backup_codes",
            table: "backup_codes",
            key: &["user_id", "code_hash"],
            refs: &[USER],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_webauthncredential",
        sides: &[],
        make: passkey,
        target: Target {
            entity: "passkeys",
            table: "passkeys",
            key: &["credential_id"],
            refs: &[USER],
            quiet: &["sign_count"],
            ..PLAIN
        },
    },
    Spec {
        source: "social_auth_usersocialauth",
        sides: &[],
        make: external_login,
        target: Target {
            entity: "external_logins",
            table: "external_logins",
            key: &["provider", "subject"],
            refs: &[USER],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_personalapikey",
        sides: &[],
        make: personal_key,
        target: Target {
            entity: "personal_api_keys",
            table: "personal_api_keys",
            refs: &[USER],
            quiet: &["last_used_at", "secure_value"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_projectsecretapikey",
        sides: &[],
        make: secret_key,
        target: Target {
            entity: "team_secret_keys",
            table: "team_secret_keys",
            refs: &[TEAM],
            quiet: &["last_used_at"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_team",
        sides: &[side("posthog_projectsecretapikey", "team_id", "id")],
        make: secret_tokens,
        target: Target {
            entity: "team_secret_tokens",
            table: "team_secret_keys",
            refs: &[TEAM],
            quiet: &["last_used_at"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_grouptypemapping",
        sides: &[],
        make: group_type,
        target: Target {
            entity: "group_types",
            table: "group_types",
            key: &["project_id", "type_index"],
            refs: &[PROJECT],
            gone: Gone::Tell,
            adopt: true,
            same: &["group_type"],
            ..PLAIN
        },
    },
];

const TAGS: &str = "posthog_taggeditem";

/// After the persons, which static cohorts and overrides need.
pub const PRODUCT: &[Spec] = &[
    Spec {
        source: "posthog_cohort",
        sides: &[],
        make: cohort,
        target: Target {
            entity: "cohorts",
            table: "cohorts",
            refs: &[PROJECT, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_action",
        sides: &[
            side("posthog_actionstep", "action_id", "id"),
            side(TAGS, "action_id", "id"),
            side(TAGS, "object_id", "id"),
        ],
        make: action,
        target: Target {
            entity: "actions",
            table: "actions",
            refs: &[PROJECT, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_featureflag",
        sides: &[
            side(TAGS, "feature_flag_id", "id"),
            side(TAGS, "object_id", "id"),
            side(
                "posthog_featureflagevaluationcontext",
                "feature_flag_id",
                "id",
            ),
        ],
        make: flag,
        target: Target {
            entity: "feature_flags",
            table: "feature_flags",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_scheduledchange",
        sides: &[side("posthog_featureflag", "id", "record_id")],
        make: scheduled_change,
        target: Target {
            entity: "scheduled_flag_changes",
            table: "scheduled_flag_changes",
            refs: &[
                Ref {
                    column: "flag_id",
                    table: "feature_flags",
                    to: ("id", "bigint"),
                    need: Need::Always,
                },
                AUTHOR,
            ],
            quiet: &["executed_at", "last_error", "last_executed_at"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_dashboarditem",
        sides: &[
            side("posthog_dashboardtile", "insight_id", "id"),
            side(TAGS, "insight_id", "id"),
            side(TAGS, "object_id", "id"),
        ],
        make: insight,
        target: Target {
            entity: "insights",
            table: "insights",
            refs: &[
                TEAM,
                AUTHOR,
                Ref {
                    column: "last_modified_by",
                    ..AUTHOR
                },
            ],
            ..PLAIN
        },
    },
    // Before the dashboards that use them.
    Spec {
        source: THEMES,
        sides: &[],
        make: color_theme,
        target: Target {
            entity: "data_color_themes",
            table: "data_color_themes",
            refs: &[
                Ref {
                    need: Need::IfGiven,
                    ..PROJECT
                },
                AUTHOR,
            ],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_quickfilter",
        sides: &[side("posthog_quickfiltercontext", "quick_filter_id", "id")],
        make: quick_filter,
        target: Target {
            entity: "quick_filters",
            table: "quick_filters",
            refs: &[TEAM],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_dashboard",
        sides: &[
            side(TAGS, "dashboard_id", "id"),
            side(TAGS, "object_id", "id"),
        ],
        make: dashboard,
        target: Target {
            entity: "dashboards",
            table: "dashboards",
            refs: &[
                TEAM,
                AUTHOR,
                Ref {
                    column: "data_color_theme_id",
                    table: "data_color_themes",
                    to: ("id", "bigint"),
                    need: Need::Never,
                },
            ],
            // Looking at a dashboard is no change of it.
            quiet: &["last_accessed_at"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_dashboardtile",
        sides: &[
            side("posthog_dashboard", "id", "dashboard_id"),
            side("posthog_dashboarditem", "id", "insight_id"),
            side("posthog_text", "id", "text_id"),
            side("posthog_buttontile", "id", "button_tile_id"),
            side("posthog_dashboardwidget", "id", "widget_id"),
        ],
        make: tile,
        target: Target {
            entity: "dashboard_tiles",
            table: "dashboard_tiles",
            refs: &[
                Ref {
                    need: Need::Always,
                    ..DASHBOARD
                },
                INSIGHT,
            ],
            ..PLAIN
        },
    },
    // An insight can be linked to one dashboard without a tile, in the oldest form.
    Spec {
        source: "posthog_dashboarditem",
        sides: &[
            side("posthog_dashboardtile", "insight_id", "id"),
            side("posthog_dashboard", "id", "dashboard_id"),
        ],
        make: old_tile,
        target: Target {
            entity: "old_dashboard_tiles",
            table: "dashboard_tiles",
            key: &["dashboard_id", "insight_id"],
            refs: &[
                Ref {
                    need: Need::Always,
                    ..DASHBOARD
                },
                Ref {
                    need: Need::Always,
                    ..INSIGHT
                },
            ],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_insightvariable",
        sides: &[],
        make: variable,
        target: Target {
            entity: "query_variables",
            table: "query_variables",
            refs: &[PROJECT],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_sharingconfiguration",
        sides: &[
            side("posthog_sharepassword", "sharing_configuration_id", "id"),
            side("posthog_sessionrecording", "id", "recording_id"),
        ],
        make: shared_link,
        target: Target {
            entity: "shared_links",
            table: "shared_links",
            key: &["token"],
            refs: &[TEAM, DASHBOARD, INSIGHT, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_sharepassword",
        sides: &[side(
            "posthog_sharingconfiguration",
            "id",
            "sharing_configuration_id",
        )],
        make: link_password,
        target: Target {
            entity: "shared_link_passwords",
            table: "shared_link_passwords",
            refs: &[
                Ref {
                    column: "token",
                    table: "shared_links",
                    to: ("token", "text"),
                    need: Need::Always,
                },
                AUTHOR,
            ],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_annotation",
        sides: &[],
        make: annotation,
        target: Target {
            entity: "annotations",
            table: "annotations",
            refs: &[
                ORGANISATION,
                Ref {
                    need: Need::IfGiven,
                    ..PROJECT
                },
                DASHBOARD,
                INSIGHT,
                AUTHOR,
            ],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_eventdefinition",
        sides: &[
            side(
                "event_definitions_eventdefinitionmetadata",
                "event_definition_id",
                "id",
            ),
            side(
                "ee_enterpriseeventdefinition",
                "eventdefinition_ptr_id",
                "id",
            ),
            side(TAGS, "event_definition_id", "id"),
            side(TAGS, "object_uuid", "id"),
        ],
        make: event_definition,
        target: Target {
            entity: "event_definitions",
            table: "event_definitions",
            key: &["project_id", "name"],
            refs: &[PROJECT],
            adopt: true,
            quiet: &["last_seen_at"],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_propertydefinition",
        sides: &[
            side(
                "event_definitions_propertydefinitionmetadata",
                "property_definition_id",
                "id",
            ),
            side(
                "ee_enterprisepropertydefinition",
                "propertydefinition_ptr_id",
                "id",
            ),
            side(TAGS, "property_definition_id", "id"),
            side(TAGS, "object_uuid", "id"),
        ],
        make: property_definition,
        target: Target {
            entity: "property_definitions",
            table: "property_definitions",
            key: &["project_id", "type", "?group_type_index", "name"],
            refs: &[PROJECT],
            adopt: true,
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_eventproperty",
        sides: &[],
        make: event_property,
        target: Target {
            entity: "event_properties",
            table: "event_properties",
            key: &["project_id", "event", "property"],
            refs: &[PROJECT],
            track: false,
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_sessionrecordingplaylist",
        sides: &[],
        make: playlist,
        target: Target {
            entity: "recording_playlists",
            table: "recording_playlists",
            refs: &[TEAM, AUTHOR],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_sessionrecordingplaylistitem",
        sides: &[side("posthog_sessionrecording", "id", "recording_id")],
        make: playlist_item,
        target: Target {
            entity: "recording_playlist_items",
            table: "recording_playlist_items",
            key: &["playlist_id", "session_id"],
            refs: &[Ref {
                column: "playlist_id",
                table: "recording_playlists",
                to: ("id", "bigint"),
                need: Need::Always,
            }],
            ..PLAIN
        },
    },
    Spec {
        source: "posthog_sessionrecording",
        sides: &[],
        make: deleted_recording,
        target: Target {
            entity: "recording_deletions",
            table: "recording_deletions",
            key: &["team_id", "session_id"],
            refs: &[TEAM],
            track: false,
            ..PLAIN
        },
    },
];

/// The products that came later, one file for each, in the order in which they refer to
/// each other. They are copied after all of [`PRODUCT`].
const LATER: &[&[Spec]] = &[
    // Before the channels, which are for both kinds of alerts.
    super::logs_alerts::SPECS,
    super::alerts::SPECS,
    super::subscriptions::SPECS,
    super::destinations::SPECS,
    super::batch_exports::SPECS,
    super::prompts::SPECS,
    super::early_access::SPECS,
    super::surveys::SPECS,
    super::errors::SPECS,
    super::experiments::SPECS,
    super::logs::SPECS,
];

/// Everything after the persons.
pub fn product() -> impl Iterator<Item = &'static Spec> {
    PRODUCT.iter().chain(LATER.iter().copied().flatten())
}

/// Files are copied with their rows.
pub const MEDIA: Target = Target {
    entity: "uploaded_media",
    table: "uploaded_media",
    refs: &[TEAM, AUTHOR],
    ..PLAIN
};

pub const PROJECT_MEMBERS: Target = Target {
    entity: "project_members",
    table: "project_members",
    key: &["project_id", "user_id"],
    refs: &[PROJECT, ORGANISATION, USER],
    ..PLAIN
};

/// Tables whose own numbers must stay clear of those of the source.
pub const NUMBERED: &[(&str, &[&str])] = &[
    ("users", &["posthog_user"]),
    ("projects", &["posthog_project", "posthog_team"]),
    ("teams", &["posthog_team", "posthog_project"]),
    ("cohorts", &["posthog_cohort"]),
    ("feature_flags", &["posthog_featureflag"]),
    ("scheduled_flag_changes", &["posthog_scheduledchange"]),
    ("actions", &["posthog_action"]),
    ("insights", &["posthog_dashboarditem"]),
    ("dashboards", &["posthog_dashboard"]),
    ("dashboard_tiles", &["posthog_dashboardtile"]),
    ("data_color_themes", &[THEMES]),
    ("shared_link_passwords", &["posthog_sharepassword"]),
    ("annotations", &["posthog_annotation"]),
    ("recording_playlists", &["posthog_sessionrecordingplaylist"]),
    ("subscriptions", &["posthog_subscription"]),
    ("experiments", &["posthog_experiment"]),
    ("experiment_holdouts", &["posthog_experimentholdout"]),
    (
        "experiment_saved_metrics",
        &["posthog_experimentsavedmetric"],
    ),
    (
        "experiment_saved_metric_links",
        &["posthog_experimenttosavedmetric"],
    ),
];

const THEMES: &str = "posthog_datacolortheme";
const DOMAINS: &str = "posthog_organizationdomain";
const DEVICES: &str = "otp_totp_totpdevice";
const PASSKEYS: &str = "posthog_webauthncredential";
/// Rules for events that are dropped when they arrive.
const FILTERS: &str = "posthog_eventfilterconfig";

fn organisation(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    if cx.env.leaving.contains(&id) {
        let reason = "are being deleted at the source and were not copied";
        cx.notes.add(Info, "", reason, id);
        return Vec::new();
    }
    // At the source members can make projects only with a licence for this feature.
    let features = old.list("available_product_features");
    let mut features = features.iter().map(|feature| &feature["key"]);
    let can_give_rights = features.any(|key| key == "organization_invite_settings");
    // An older version without the column had no such limit.
    let is_allowed = |name: &str| old.get(name).as_bool() != Some(false);
    // An empty list lets nobody in, as at the source.
    let domains = old.is("enforce_verified_domains").then(|| {
        let domains = cx.side(DOMAINS, "organization_id", old).iter();
        let domains = domains.filter(|domain| !domain.get("verified_at").is_null());
        let domains = domains.filter_map(|domain| Some(domain.text("domain")?.to_lowercase()));
        domains.collect::<BTreeSet<String>>()
    });
    one(json!({
        "id": id,
        "members_can_create_projects": can_give_rights && old.is("members_can_create_projects"),
        "members_can_invite": old.is("members_can_invite"),
        "members_can_use_personal_api_keys": is_allowed("members_can_use_personal_api_keys"),
        "members_can_see_org_members": is_allowed("members_can_see_org_members"),
        "allow_publicly_shared_resources": is_allowed("allow_publicly_shared_resources"),
        "allowed_domains": domains,
        "default_anonymize_ips": old.is("default_anonymize_ips"),
        "name": old.any_text(&["name"]),
        "slug": old.text("slug").unwrap_or(&id),
        "enforce_2fa": old.is("enforce_2fa"),
        "created_at": old.time(&["created_at"]),
    }))
}

/// Whose account was deleted here does not come back.
pub const ERASED: &str = "have the address of somebody who has deleted their account here. That address was not \
                      copied. Delete them at the source too";

/// What the web app keeps for a person. Mails that somebody has turned off at PostHog are not
/// sent here, and what they turned off is kept for the day when one of them is.
fn personal(old: &Old) -> Value {
    let mut settings = serde_json::Map::new();
    if let Some(theme @ ("light" | "dark" | "system")) = old.text("theme_mode") {
        settings.insert("theme".into(), json!(theme));
    }
    if let Some(mails) = given(old.get("partial_notification_settings"))
        && !is_blank(mails)
    {
        settings.insert("posthog_notifications".into(), mails.clone());
    }
    Value::Object(settings)
}

fn user(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    // One that was copied before is known to be deleted.
    let is_known = old
        .number("id")
        .is_some_and(|id| cx.env.known_users.contains(&id));
    if !is_known && cx.env.is_erased(old.any_text(&["email"])) {
        cx.notes.add(Warning, "", ERASED, old.id("id"));
        return Vec::new();
    }
    let names = [old.any_text(&["first_name"]), old.any_text(&["last_name"])];
    let password = old.text("password").filter(|text| !text.starts_with('!'));
    let mut devices = cx.side(DEVICES, "user_id", old).iter();
    let has_device = devices.any(|device| device.is("confirmed"));
    let mut passkeys = cx.side(PASSKEYS, "user_id", old).iter();
    let only_passkey = old.is("passkeys_enabled_for_2fa")
        && !has_device
        && passkeys.any(|passkey| passkey.get("verified") != &json!(false));
    // Without the passkey the password alone would let somebody in, who may have stolen it.
    let password = password.filter(|_| !only_passkey);
    if only_passkey && old.is("is_active") {
        let id = old.id("id");
        let reason = "have a passkey as their only second factor, which does not work here. They \
                      were copied without their password, so that it is not enough alone: they \
                      need a link to set a new one, and then set up an authenticator app";
        cx.notes.add(Warning, "", reason, &id);
        let name = names.join(" ");
        let todo = "Send these people a link for a new password (Members and invites): their second \
                    factor was a passkey";
        cx.todo(old, name.trim(), &format!("user {id}"), todo);
    }
    // Null: from before addresses were checked.
    let is_verified = old.get("is_email_verified").as_bool() != Some(false);
    one(json!({
        "id": old.get("id"),
        "uuid": old.get("uuid"),
        "email": old.any_text(&["email"]),
        "name": names.join(" ").trim(),
        "password_hash": password,
        "second_factor_due": only_passkey,
        "settings": personal(old),
        "is_active": old.is("is_active"),
        "is_instance_admin": old.is("is_staff"),
        "email_verified_at": is_verified.then(|| old.time(&["date_joined"])),
        "created_at": old.time(&["date_joined"]),
    }))
}

fn last_place(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "id": old.get("id"),
        "last_organization_id": old.get("current_organization_id"),
        "last_team_id": old.get("current_team_id"),
    }))
}

fn member(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let level = old.number("level").unwrap_or_default();
    if !matches!(level, 1 | 8 | 15) {
        let reason = "have a level that the new instance does not know, and were not copied";
        cx.notes.add(Blocker, "", reason, old.id("id"));
        return Vec::new();
    }
    one(json!({
        "id": old.get("id"),
        "organization_id": old.get("organization_id"),
        "user_id": old.get("user_id"),
        "level": level,
        "joined_at": old.time(&["joined_at"]),
    }))
}

/// Also takes rows of `posthog_team`, for a source from before there were projects.
fn project(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.number("id").unwrap_or_default();
    if old.is("is_pending_deletion") {
        let reason = "are being deleted at the source and were not copied";
        cx.notes.add(Info, "", reason, id);
        return Vec::new();
    }
    let access = cx.env.access.get(&id);
    one(json!({
        "id": id,
        "organization_id": old.get("organization_id"),
        "name": old.any_text(&["name"]),
        // Nobody knows about a project without environments, so it stays closed.
        "is_private": access.is_none_or(|access| access.is_private),
        "created_at": old.time(&["created_at"]),
    }))
}

/// Columns of `posthog_team` that have a column of their own here, or must not be copied.
const NOT_SETTINGS: &[&str] = &[
    "id",
    "uuid",
    "name",
    "organization_id",
    "project_id",
    "parent_team_id",
    "created_at",
    "updated_at",
    "api_token",
    "secret_api_token",
    "secret_api_token_backup",
    "signup_token",
    "slack_incoming_webhook",
    "timezone",
    "week_start_day",
    "anonymize_ips",
    "person_processing_opt_out",
    "session_recording_opt_in",
    "session_recording_retention_period",
    "session_recording_retention_period_days",
    "drop_events_older_than",
    "test_account_filters",
    "path_cleaning_filters",
    "app_urls",
    "ingested_event",
    "access_control",
    // Large lists from before there were definitions.
    "event_names",
    "event_names_with_usage",
    "event_properties",
    "event_properties_with_usage",
    "event_properties_numerical",
];

fn team(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.number("id").unwrap_or_default();
    if cx.env.deleted_teams.contains(&id) {
        let reason = "are being deleted at the source and were not copied";
        cx.notes.add(Info, "", reason, id);
        return Vec::new();
    }
    let known = KNOWN.get("posthog_team").map(|table| &table.columns);
    let mut settings: Map<String, Value> = old
        .0
        .iter()
        .filter(|(name, value)| {
            !value.is_null()
                && !NOT_SETTINGS.contains(&name.as_str())
                && known.is_some_and(|known| known.contains_key(*name))
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let filter = cx.side(FILTERS, "team_id", old).first();
    let filter = filter.filter(|filter| filter.text("mode") == Some("live"));
    if let Some(tree) = filter.and_then(|filter| given(filter.get("filter_tree"))) {
        if EventFilter::parse(tree).is_some() {
            settings.insert(event_filter::SETTING.into(), tree.clone());
        } else {
            let reason = "have a filter that drops events, and it cannot be read. All events are \
                          stored here";
            cx.notes.add(Warning, "", reason, id);
        }
    }
    let mode = old.get("modifiers")["personsOnEventsMode"].as_str();
    let is_current = !mode
        .unwrap_or(cx.env.person_mode)
        .ends_with("properties_on_events");
    let days = match old.text("session_recording_retention_period") {
        Some("90d") => 90,
        Some("1y") => 365,
        Some("5y") => 1825,
        _ => 30,
    };
    let own = |name: &str| old.or(name, json!([]));
    one(json!({
        "id": id,
        "uuid": old.get("uuid"),
        "project_id": old.number("project_id").unwrap_or(id),
        "name": old.any_text(&["name"]),
        "api_token": old.get("api_token"),
        "timezone": old.text("timezone").unwrap_or("UTC"),
        "week_starts_monday": old.number("week_start_day") == Some(1),
        "anonymize_ips": old.is("anonymize_ips"),
        "person_properties_current": is_current,
        "person_processing_opt_out": old.is("person_processing_opt_out"),
        "cookieless_enabled": old.number("cookieless_server_hash_mode").unwrap_or(0) > 0,
        "drop_events_older_than": old.get("drop_events_older_than"),
        "replay_enabled": old.is("session_recording_opt_in"),
        "replay_retention_days": days,
        "test_account_filters": own("test_account_filters"),
        "path_cleaning_filters": own("path_cleaning_filters"),
        "app_urls": texts(old, "app_urls"),
        "settings": settings,
        "ingested_event": old.is("ingested_event"),
        "created_at": old.time(&["created_at"]),
    }))
}

/// The link in the mail has the id of the invite.
fn invite(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    let Some(created) = old.moment("created_at") else {
        return Vec::new();
    };
    if cx.env.is_erased(old.any_text(&["target_email"])) {
        cx.notes.add(Warning, "", ERASED, id);
        return Vec::new();
    }
    let expires = created + Duration::days(3);
    let (Some(email), true) = (old.text("target_email"), expires > cx.env.now) else {
        cx.notes
            .add(Info, "", "have expired and were not copied", id);
        return Vec::new();
    };
    if !is_blank(old.get("private_project_access")) {
        let reason = "also give access to private projects. That part was not copied";
        cx.notes.add(Warning, "", reason, &id);
    }
    one(json!({
        "id": id,
        "organization_id": old.get("organization_id"),
        "email": email,
        "level": old.or("level", json!(1)),
        "token_hash": bytes(&sha256(&id)),
        "created_by": old.get("created_by_id"),
        "expires_at": expires,
        "created_at": created,
    }))
}

fn second_factor(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !old.is("confirmed") {
        return Vec::new();
    }
    let user = old.number("user_id").unwrap_or_default();
    let key = old.any_text(&["key"]);
    let key: Option<Vec<u8>> = (0..key.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(key.get(n..n + 2)?, 16).ok())
        .collect();
    let Some(key) = key.filter(|key| !key.is_empty()) else {
        let reason = "have a second factor that cannot be read. It was not copied";
        cx.notes.add(Blocker, "", reason, user);
        return Vec::new();
    };
    let sealed = cx.env.secrets.seal(&format!("totp:{user}"), &key);
    one(json!({
        "user_id": user,
        "encrypted_secret": bytes(&sealed),
        "confirmed_at": old.time(&["created_at"]),
        "last_step": old.number("last_t").unwrap_or(-1),
    }))
}

fn backup_code(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let device = cx.side("otp_static_staticdevice", "id", old).first();
    let device = device.filter(|device| device.get("confirmed") != &json!(false));
    let (Some(code), Some(user)) = (
        old.text("token"),
        device.and_then(|device| device.number("user_id")),
    ) else {
        return Vec::new();
    };
    let hash = cx.env.secrets.code_hash(app_core::ids::UserId(user), code);
    one(json!({"user_id": user, "code_hash": hash}))
}

fn passkey(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.get("verified") == &json!(false) {
        return Vec::new();
    }
    one(json!({
        "credential_id": old.get("credential_id"),
        "user_id": old.get("user_id"),
        "name": old.any_text(&["label"]),
        "public_key": old.get("public_key"),
        "sign_count": old.or("counter", json!(0)),
        "transports": texts(old, "transports"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn external_login(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "provider": old.get("provider"),
        "subject": old.get("uid"),
        "user_id": old.get("user_id"),
    }))
}

fn key_hash(key: &str) -> String {
    format!("sha256${}", hex(&sha256(key)))
}

fn personal_key(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let plain = old.text("value").map(key_hash);
    let Some(hash) = old.text("secure_value").map(str::to_owned).or(plain) else {
        let reason = "have no value, so they never worked and were not copied";
        cx.notes.add(Warning, "", reason, old.id("id"));
        return Vec::new();
    };
    // Keys from before there were scopes may do everything.
    let scopes = old.list("scopes");
    let scopes = if scopes.is_empty() || scopes.contains(&json!("*")) {
        json!(["*"])
    } else {
        texts(old, "scopes")
    };
    // There an empty list is no limit, here it would allow nothing.
    let limit = |name: &str| given(old.get(name)).filter(|_| !old.list(name).is_empty());
    one(json!({
        "id": old.id("id"),
        "user_id": old.get("user_id"),
        "label": old.any_text(&["label"]),
        "secure_value": hash,
        "mask_value": old.any_text(&["mask_value"]),
        "scopes": scopes,
        "scoped_teams": limit("scoped_teams"),
        "scoped_organizations": limit("scoped_organizations"),
        "created_at": old.time(&["created_at"]),
        "last_used_at": old.get("last_used_at"),
        "expires_at": old.get("expires_at"),
    }))
}

fn made_uuid(name: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes())
}

fn secret_key(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let id = old.id("id");
    one(json!({
        "id": made_uuid(&format!("posthog_projectsecretapikey:{id}")),
        "team_id": old.get("team_id"),
        "label": old.any_text(&["label"]),
        "secure_value": old.get("secure_value"),
        "mask_value": old.any_text(&["mask_value"]),
        "scopes": texts(old, "scopes"),
        "created_at": old.time(&["created_at"]),
        "last_used_at": old.get("last_used_at"),
    }))
}

/// The older secret tokens, in columns of the environment.
fn secret_tokens(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let mut rows = Vec::new();
    for (name, label) in [
        ("secret_api_token", "Secret token"),
        (
            "secret_api_token_backup",
            "Secret token before the last change",
        ),
    ] {
        let Some(token) = old.text(name) else {
            continue;
        };
        let hash = key_hash(token);
        let keys = cx.side("posthog_projectsecretapikey", "team_id", old);
        let is_there = keys
            .iter()
            .any(|key| key.text("secure_value") == Some(&hash));
        if is_there || cx.env.revoked.contains(&hash) {
            continue;
        }
        let start: String = token.chars().take(4).collect();
        let count = token.chars().count();
        let end: String = token.chars().skip(count.saturating_sub(4)).collect();
        rows.push(json!({
            "id": made_uuid(&hash),
            "team_id": old.get("id"),
            "label": label,
            "secure_value": hash,
            "mask_value": format!("{start}...{end}"),
            "scopes": ["feature_flag:read"],
            "created_at": old.time(&["created_at"]),
            "last_used_at": null,
        }));
    }
    rows.into_iter().flat_map(one).collect()
}

fn group_type(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "project_id": cx.project(old),
        "type_index": old.get("group_type_index"),
        "group_type": old.get("group_type"),
        "name_singular": old.get("name_singular"),
        "name_plural": old.get("name_plural"),
    }))
}

fn cohort(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let is_static = old.is("is_static");
    let conversion = convert_cohort(CohortRow {
        filters: given(old.get("filters")),
        groups: given(old.get("groups")),
        query: given(old.get("query")),
        is_static,
    });
    let (filters, query) = cohort_columns(cx.converted(&old.id("id"), conversion));
    one(json!({
        "id": old.get("id"),
        "project_id": cx.project(old),
        "name": old.any_text(&["name"]),
        "description": old.any_text(&["description"]),
        "is_static": is_static,
        "filters": filters,
        "query": query,
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["created_at"]),
    }))
}

/// For columns that cannot be null.
fn or_empty(value: Value) -> Value {
    if value.is_null() { json!({}) } else { value }
}

fn action(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let mut steps: Vec<&Old> = cx
        .side("posthog_actionstep", "action_id", old)
        .iter()
        .collect();
    steps.sort_by_key(|step| step.number("id"));
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|step| Value::Object(step.0.clone()))
        .collect();
    let conversion = convert_action(given(old.get("steps_json")), &steps);
    let steps = cx.converted(&old.id("id"), conversion);
    one(json!({
        "id": old.get("id"),
        "project_id": cx.project(old),
        "name": old.any_text(&["name"]),
        "description": old.any_text(&["description"]),
        "steps": if steps.is_null() { json!([]) } else { steps },
        "tags": cx.tags(old, "action_id", "object_id", "action"),
        // Web analytics shows these first as goals.
        "pinned_at": old.get("pinned_at"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at", "updated_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

#[allow(clippy::cast_precision_loss)]
fn flag(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let id = old.id("id");
    let encrypted = old.is("has_encrypted_payloads");
    let conversion = convert_flag(FlagRow {
        filters: old.get("filters"),
        rollout_percentage: old.number("rollout_percentage").map(|n| n as f64),
        has_encrypted_payloads: encrypted,
        old: cx.env.old_flags,
    });
    let mut filters = or_empty(cx.converted(&id, conversion));
    let payloads = filters.get_mut("payloads").and_then(Value::as_object_mut);
    if let Some(payloads) = payloads.filter(|_| encrypted) {
        payloads.retain(|_, payload| {
            let Some(text) = payload.as_str() else {
                return true;
            };
            let plain = match cx.env.payload_keys.open(text) {
                Ok(Opened::Plaintext) => text.to_owned(),
                Ok(Opened::Decrypted { plain, .. }) => plain.expose().to_owned(),
                Err(_) => {
                    let reason = "have an encrypted payload that no key opens. It was left out: \
                                  the SDKs get none";
                    cx.notes.add(Blocker, "", reason, &id);
                    return false;
                }
            };
            let sealed = cx.env.secrets.seal_text("flag_payload", &plain);
            *payload = json!(sealed);
            true
        });
    }
    let team = old.number("team_id").and_then(|id| cx.env.teams.get(&id));
    if team.is_some_and(|team| cx.env.environments(team.project) > 1) {
        let severity = if old.is("is_remote_configuration") {
            Warning
        } else {
            Info
        };
        // `/flags` there reads the flags of the environment of the token, and saving a flag
        // moves it to the main environment. Copies elsewhere would switch features on.
        let reason = "belong to a project with more than one environment. The SDKs get them only \
                      with the token of the environment that has them, at the source and here. \
                      Payloads of remote config are given to all its environments there, here \
                      only to that one";
        cx.notes.add(severity, "", reason, &id);
    }
    let contexts = cx.side(
        "posthog_featureflagevaluationcontext",
        "feature_flag_id",
        old,
    );
    let mut contexts: Vec<&String> = contexts
        .iter()
        .filter_map(|link| cx.env.contexts.get(link.text("evaluation_context_id")?))
        .collect();
    contexts.sort();
    contexts.dedup();
    let contexts = json!(contexts);
    let mut known = |name: &str, all: &[&str], reason| {
        let value = old.text(name).unwrap_or(all[0]);
        if all.contains(&value) {
            return json!(value);
        }
        cx.notes.add(Blocker, name, reason, &id);
        json!(all[0])
    };
    let reason = "have a value that the new instance does not know. The usual one is set";
    let runtime = known("evaluation_runtime", &["all", "server", "client"], reason);
    let bucketing = known(
        "bucketing_identifier",
        &["distinct_id", "device_id"],
        reason,
    );
    let updated = old.time(&["updated_at", "created_at"]);
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "key": old.get("key"),
        "name": old.any_text(&["name"]),
        "filters": filters,
        "active": old.is("active"),
        "ensure_experience_continuity": old.is("ensure_experience_continuity"),
        "evaluation_runtime": runtime,
        "bucketing_identifier": bucketing,
        "is_remote_configuration": old.is("is_remote_configuration"),
        "has_encrypted_payloads": encrypted,
        "evaluation_contexts": contexts,
        "tags": cx.tags(old, "feature_flag_id", "object_id", "featureflag"),
        "version": old.or("version", json!(1)),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": updated,
        "archived_at": old.is("archived").then_some(updated.clone()),
    }))
}

fn scheduled_change(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !old.get("executed_at").is_null() || old.text("model_name") != Some("FeatureFlag") {
        return Vec::new();
    }
    let id = old.id("id");
    let flag = cx.side("posthog_featureflag", "id", old).first();
    let has_payloads = !is_blank(&old.get("payload")["value"]["payloads"]);
    if has_payloads && flag.is_none_or(|flag| flag.is("has_encrypted_payloads")) {
        let reason = "change encrypted payloads. They were not copied: plan them again";
        cx.notes.add(Warning, "", reason, id);
        return Vec::new();
    }
    one(json!({
        "id": old.get("id"),
        "flag_id": old.text("record_id").and_then(|id| id.parse::<i64>().ok()),
        "change": old.get("payload"),
        "run_at": old.get("scheduled_at"),
        "created_by": old.get("created_by_id"),
        "is_recurring": old.is("is_recurring"),
        "recurrence_interval": old.text("recurrence_interval").filter(|text| !text.is_empty()),
        "cron_expression": old.text("cron_expression").filter(|text| !text.is_empty()),
        "timezone": old.get("timezone"),
        "end_date": old.get("end_date"),
        "last_executed_at": old.get("last_executed_at"),
    }))
}

/// Tiles that are shown. Null counts as not deleted.
fn is_live(row: &Old) -> bool {
    !row.is("deleted")
}

/// For the note at the numbers: they are calculated without these parts.
fn lost_parts(conversion: &Conversion) -> Value {
    let lost = conversion.lost.iter();
    lost.map(|note| json!({"path": note.path, "message": note.message}))
        .collect()
}

/// Filters of a dashboard or tile. What is lost of them is in `import_loss`, until somebody
/// saves other ones.
fn filters_with_loss(cx: &mut Cx<'_>, id: &str, conversion: Conversion) -> Value {
    let lost = (conversion.outcome != Outcome::Ready).then(|| lost_parts(&conversion));
    let mut filters = or_empty(cx.converted(id, conversion));
    if let (Some(lost), Some(filters)) = (lost, filters.as_object_mut()) {
        filters.insert("import_loss".into(), lost);
    }
    filters
}

fn insight(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !is_live(old) {
        return Vec::new();
    }
    let on_dashboard = cx
        .side("posthog_dashboardtile", "insight_id", old)
        .iter()
        .any(is_live);
    let was_saved = old.get("saved").as_bool().unwrap_or(true);
    if !was_saved && !on_dashboard && old.get("dashboard_id").is_null() {
        // Old history of what somebody looked at.
        return Vec::new();
    }
    let (query, filters) = (old.get("query"), old.get("filters"));
    let conversion = convert_insight(given(query), given(filters));
    let lost = lost_parts(&conversion);
    // What could not be read is only in the source, so that is kept too.
    let imported = if conversion.outcome == Outcome::Ready {
        given(filters).filter(|filters| !is_blank(filters)).cloned()
    } else {
        Some(
            json!({"outcome": conversion.outcome, "lost": lost, "query": query,
            "filters": filters}),
        )
    };
    let query = cx.converted(&old.id("id"), conversion);
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "short_id": old.get("short_id"),
        "name": old.any_text(&["name", "derived_name"]),
        "description": old.any_text(&["description"]),
        "query": or_empty(query),
        "imported_filters": imported,
        "favorited": old.is("favorited"),
        "tags": cx.tags(old, "insight_id", "object_id", "insight"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at", "last_modified_at"]),
        "updated_at": old.time(&["last_modified_at", "updated_at", "created_at"]),
        "last_modified_at": old.time(&["last_modified_at", "updated_at", "created_at"]),
        "last_modified_by": old.get("last_modified_by_id"),
    }))
}

/// How tiles are grouped. The titles of groups had a place of their own before.
fn customization(old: &Value) -> Value {
    let mut out = json!({});
    for key in [
        "tile_spacing",
        "layout_compaction",
        "group_display",
        "groups",
    ] {
        if let Some(value) = old.get(key).filter(|value| !value.is_null()) {
            out[key] = value.clone();
        }
    }
    for (key, title) in old["group_titles"].as_object().into_iter().flatten() {
        if !out["groups"].is_object() {
            out["groups"] = json!({});
        }
        if !out["groups"][key].is_object() {
            out["groups"][key] = json!({});
        }
        out["groups"][key]["title"] = title.clone();
    }
    out
}

/// The colours that come with PostHog. Here its own ones are in their place.
const SHIPPED_THEME: [&str; 15] = [
    "#1d4aff", "#621da6", "#42827e", "#ce0e74", "#f14f58", "#7c440e", "#529a0a", "#0476fb",
    "#fe729e", "#35416b", "#41cbc4", "#b64b02", "#e4a604", "#a56eff", "#30d5c8",
];

fn color_theme(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let colors = texts(old, "colors");
    let team = old.number("team_id");
    let is_shipped = team.is_none() && colors == json!(SHIPPED_THEME);
    if old.is("deleted") || is_shipped || is_blank(&colors) {
        return Vec::new();
    }
    let project = team.map(|id| cx.env.teams.get(&id).map_or(id, |team| team.project));
    one(json!({
        "id": old.get("id"),
        "project_id": project,
        "name": old.any_text(&["name"]),
        "colors": colors,
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn quick_filter(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let places = cx.side("posthog_quickfiltercontext", "quick_filter_id", old);
    let mut contexts: Vec<&str> = places
        .iter()
        .filter_map(|one| one.text("context"))
        .collect();
    contexts.sort_unstable();
    contexts.dedup();
    let kind = match old.text("type") {
        Some("auto-discovery") => "auto-discovery",
        _ => "manual-options",
    };
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "name": old.any_text(&["name"]),
        "property_name": old.any_text(&["property_name"]),
        "type": kind,
        "options": old.list("options"),
        "contexts": contexts,
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["updated_at", "created_at"]),
    }))
}

fn dashboard(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !is_live(old) {
        return Vec::new();
    }
    let conversion = convert_dashboard_filters(old.get("filters"));
    let filters = filters_with_loss(cx, &old.id("id"), conversion);
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "name": old.any_text(&["name"]),
        "description": old.any_text(&["description"]),
        "pinned": old.is("pinned"),
        "filters": filters,
        "variables": old.or("variables", json!({})),
        "customization": customization(old.get("customization")),
        "breakdown_colors": old.list("breakdown_colors"),
        "data_color_theme_id": old.get("data_color_theme_id"),
        "quick_filter_ids": old.list("quick_filter_ids"),
        "last_accessed_at": old.get("last_accessed_at"),
        "tags": cx.tags(old, "dashboard_id", "object_id", "dashboard"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["created_at"]),
    }))
}

fn tile(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let dashboard = cx.side("posthog_dashboard", "id", old).first();
    let Some(dashboard) = dashboard.filter(|board| is_live(old) && is_live(board)) else {
        return Vec::new();
    };
    let team = dashboard.get("team_id").clone();
    let insight = cx.side("posthog_dashboarditem", "id", old).first();
    let text = cx.side("posthog_text", "id", old).first();
    let button = cx.side("posthog_buttontile", "id", old).first();
    let widget = cx.side("posthog_dashboardwidget", "id", old).first();
    let mut lost = None;
    match insight {
        Some(insight) if !is_live(insight) => return Vec::new(),
        Some(insight) if insight.get("team_id") != &team => {
            lost = Some("show an insight of another environment. They were not copied");
        }
        None if text.is_none() && button.is_none() && widget.is_none() => {
            lost = Some("are of a kind that the new instance does not have. They were not copied");
        }
        _ => {}
    }
    // Only one of them, as in the source.
    let body = text
        .filter(|_| insight.is_none())
        .map(|text| text.any_text(&["body"]).to_owned());
    let button = button.filter(|_| insight.is_none() && body.is_none());
    let widget = widget.filter(|_| insight.is_none() && body.is_none() && button.is_none());
    let button = button.map(|button| {
        json!({"url": button.any_text(&["url"]), "text": button.any_text(&["text"]),
            "placement": button.or("placement", json!("left")),
            "style": button.or("style", json!("primary"))})
    });
    let widget = widget.map(|widget| {
        json!({"widget_type": widget.any_text(&["widget_type"]),
            "name": widget.any_text(&["name"]), "description": widget.any_text(&["description"]),
            "config": widget.or("config", json!({}))})
    });
    if let Some(reason) = lost {
        cx.notes.add(Warning, "", reason, old.id("id"));
        return Vec::new();
    }
    let insight = insight.map(|insight| insight.get("id").clone());
    let overrides = convert_tile_overrides(old.get("filters_overrides"));
    let overrides = filters_with_loss(cx, &old.id("id"), overrides);
    one(json!({
        "id": old.get("id"),
        "team_id": team,
        "dashboard_id": old.get("dashboard_id"),
        "insight_id": insight,
        "text_body": body,
        "button": button,
        "widget": widget,
        "group_key": old.text("group_key").filter(|key| !key.is_empty()),
        "show_description": old.is("show_description"),
        "layouts": old.or("layouts", json!({})),
        "color": old.get("color"),
        "transparent_background": old.is("transparent_background"),
        "badge": old.text("badge").filter(|badge| !badge.is_empty()),
        "filters_overrides": overrides,
    }))
}

fn old_tile(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let tiles = cx.side("posthog_dashboardtile", "insight_id", old);
    // Also a deleted one: somebody took it off the dashboard.
    let has_tile = tiles
        .iter()
        .any(|tile| tile.get("dashboard_id") == old.get("dashboard_id"));
    let dashboard = cx.side("posthog_dashboard", "id", old).first();
    let same_team = dashboard.is_some_and(|board| board.get("team_id") == old.get("team_id"));
    if !is_live(old) || has_tile || !same_team || !dashboard.is_some_and(is_live) {
        return Vec::new();
    }
    one(json!({
        "team_id": old.get("team_id"),
        "dashboard_id": old.get("dashboard_id"),
        "insight_id": old.get("id"),
        "layouts": old.or("layouts", json!({})),
        "color": old.get("color"),
    }))
}

fn variable(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let values_query = old.text("values_query");
    let is_elsewhere = old.text("values_query_connection_id").is_some();
    if values_query.is_some() && is_elsewhere {
        let reason = "have a query for their choices that runs in another database. They keep \
                      their value, and have no list to choose from";
        cx.notes.add(Warning, "", reason, old.id("id"));
    }
    let name = old.any_text(&["name"]);
    let made: String = name
        .to_lowercase()
        .replace(' ', "_")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    one(json!({
        "id": old.get("id"),
        "project_id": cx.project(old),
        "name": name,
        "code_name": old.text("code_name").unwrap_or(&made),
        "type": old.any_text(&["type"]),
        "default_value": old.get("default_value"),
        "options": old.or("values", json!([])),
        "is_multi": old.is("is_multi"),
        "values_query": values_query.filter(|_| !is_elsewhere),
    }))
}

fn shared_link(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let Some(token) = old.text("access_token") else {
        return Vec::new();
    };
    let recording = cx.side("posthog_sessionrecording", "id", old).first();
    let recording = recording
        .and_then(|row| row.text("session_id"))
        .map(str::to_owned);
    let targets = [old.get("dashboard_id"), old.get("insight_id")];
    let count = targets.iter().filter(|id| !id.is_null()).count();
    if count + usize::from(recording.is_some()) != 1 {
        if old.is("enabled") {
            let reason = "lead to something that the new instance does not have. They were not \
                          copied and stop working";
            cx.notes.add(Warning, "", reason, old.id("id"));
        }
        return Vec::new();
    }
    let team = old.number("team_id").unwrap_or_default();
    let mut enabled = old.is("enabled");
    let organisation = cx.env.teams.get(&team).map(|team| &team.organisation);
    if organisation.is_none_or(|id| cx.env.no_links.contains(id)) {
        enabled = false;
    }
    let passwords = cx.side("posthog_sharepassword", "sharing_configuration_id", old);
    let has_password = passwords.iter().any(|password| password.is("is_active"));
    if old.is("password_required") && !has_password && enabled {
        let reason = "need a password, but have none. Nobody can open them, until somebody adds \
                      a password or lets in everybody";
        cx.notes.add(Warning, "", reason, old.id("id"));
    }
    one(json!({
        "token": token,
        "team_id": team,
        "dashboard_id": old.get("dashboard_id"),
        "insight_id": old.get("insight_id"),
        "recording_session_id": recording,
        "enabled": enabled,
        "settings": old.or("settings", json!({})),
        "created_by": old.get("shared_by_id"),
        "created_at": old.time(&["created_at"]),
        "expires_at": old.get("expires_at"),
        "needs_password": old.is("password_required"),
    }))
}

fn link_password(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let link = cx.side("posthog_sharingconfiguration", "id", old).first();
    let Some(link) = link.filter(|link| link.is("password_required") && old.is("is_active")) else {
        return Vec::new();
    };
    one(json!({
        "id": old.get("id"),
        "token": link.get("access_token"),
        "password_hash": old.get("password_hash"),
        "note": old.any_text(&["note"]),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn annotation(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let team = old.number("team_id").and_then(|id| cx.env.teams.get(&id));
    let organisation = given(old.get("organization_id")).cloned();
    let organisation = organisation.or(team.map(|team| json!(team.organisation)));
    let project = team.map(|team| team.project);
    let (mut dashboard, mut insight) = (Value::Null, Value::Null);
    let scope = old.text("scope").unwrap_or("project");
    match scope {
        "dashboard" => dashboard = old.get("dashboard_id").clone(),
        "dashboard_item" => insight = old.get("dashboard_item_id").clone(),
        _ => {}
    }
    let has_place = match scope {
        "project" | "organization" => true,
        "dashboard" | "dashboard_item" => !(dashboard.is_null() && insight.is_null()),
        _ => false,
    };
    if !has_place {
        let reason = "belong to something that cannot have annotations here, such as a recording. \
                      They were not copied";
        cx.notes.add(Warning, "", reason, old.id("id"));
        return Vec::new();
    }
    one(json!({
        "id": old.get("id"),
        "organization_id": organisation,
        "project_id": project.filter(|_| scope != "organization"),
        "dashboard_id": dashboard,
        "insight_id": insight,
        "content": old.any_text(&["content", "emoji"]),
        "date_marker": old.time(&["date_marker", "created_at"]),
        "hidden": old.is("hidden_in_user_interface"),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at", "date_marker"]),
    }))
}

/// Description and marks, from the new table or the older one.
fn described<'a>(cx: &'a Cx<'_>, old: &Old, tables: [(&str, &str); 2]) -> Option<&'a Old> {
    let mut found = tables
        .into_iter()
        .filter_map(|(table, column)| cx.side(table, column, old).first());
    found.next()
}

fn event_definition(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let tables = [
        (
            "event_definitions_eventdefinitionmetadata",
            "event_definition_id",
        ),
        ("ee_enterpriseeventdefinition", "eventdefinition_ptr_id"),
    ];
    let more = described(cx, old, tables);
    one(json!({
        "project_id": cx.project(old),
        "name": old.get("name"),
        "description": more.map_or("", |more| more.any_text(&["description"])),
        "tags": cx.tags(old, "event_definition_id", "object_uuid", "eventdefinition"),
        "verified": more.is_some_and(|more| more.is("verified")),
        "hidden": more.is_some_and(|more| more.is("hidden")),
        "first_seen_at": old.get("created_at"),
        "last_seen_at": old.get("last_seen_at"),
    }))
}

fn property_definition(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let kind = old.number("type").unwrap_or(1);
    let group = old.number("group_type_index").filter(|_| kind == 3);
    if !(1..=4).contains(&kind) || (kind == 3) != group.is_some() {
        let reason = "have a type that means nothing. They were not copied";
        cx.notes.add(Warning, "", reason, old.id("id"));
        return Vec::new();
    }
    let tables = [
        (
            "event_definitions_propertydefinitionmetadata",
            "property_definition_id",
        ),
        (
            "ee_enterprisepropertydefinition",
            "propertydefinition_ptr_id",
        ),
    ];
    let more = described(cx, old, tables);
    one(json!({
        "project_id": cx.project(old),
        "type": kind,
        "group_type_index": group,
        "name": old.get("name"),
        "property_type": old.get("property_type"),
        "description": more.map_or("", |more| more.any_text(&["description"])),
        "tags": cx.tags(old, "property_definition_id", "object_uuid", "propertydefinition"),
        "verified": more.is_some_and(|more| more.is("verified")),
        "hidden": more.is_some_and(|more| more.is("hidden")),
    }))
}

fn event_property(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    one(json!({
        "project_id": cx.project(old),
        "event": old.get("event"),
        "property": old.get("property"),
    }))
}

fn playlist(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    if old.is("pinned") {
        let reason = "were pinned to the top of the list, which the new instance does not do";
        cx.notes.add(Info, "", reason, old.id("id"));
    }
    one(json!({
        "id": old.get("id"),
        "team_id": old.get("team_id"),
        "short_id": old.get("short_id"),
        "name": old.any_text(&["name", "derived_name"]),
        "description": old.any_text(&["description"]),
        "filters": old.or("filters", json!({})),
        "created_by": old.get("created_by_id"),
        "created_at": old.time(&["created_at"]),
    }))
}

fn playlist_item(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    let recording = cx.side("posthog_sessionrecording", "id", old).first();
    let session = recording.and_then(|row| row.text("session_id"));
    let Some(session) = old.text("session_id").or(session) else {
        return Vec::new();
    };
    if old.is("deleted") {
        return Vec::new();
    }
    one(json!({"playlist_id": old.get("playlist_id"), "session_id": session}))
}

fn deleted_recording(_: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if !old.is("deleted") {
        return Vec::new();
    }
    one(json!({"team_id": old.get("team_id"), "session_id": old.get("session_id")}))
}
