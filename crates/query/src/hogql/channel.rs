//! `$channel_type` of a session: where its visitor came from. The rules are PostHog's.

use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::Value;

use super::schema::Shared;
use super::sql::{Name, Sql, func, infix};

/// A line is `source` or `medium`, the channel if someone paid for it, the channel if
/// not, and all names that have these. From PostHog's `channel_definitions.json` (MIT),
/// where a name without a channel already takes the one of its domain.
const NAMES: &str = include_str!("channels.txt");

struct Names {
    names: Vec<Sql>,
    /// The line of each name, from 1.
    lines: Vec<Sql>,
    /// Twice the line, and one more if someone paid.
    numbers: Vec<Sql>,
    channels: Vec<Sql>,
}

impl Names {
    fn read(kind: &str) -> Self {
        let mut all = Self {
            names: vec![],
            lines: vec![],
            numbers: vec![],
            channels: vec![],
        };
        let mut number = 0;
        for line in NAMES.lines() {
            let mut parts = line.split('\t');
            if parts.next() != Some(kind) {
                continue;
            }
            number += 1;
            let mut channel = || Sql::Text(parts.next().unwrap_or_default());
            let (paid, organic) = (channel(), channel());
            all.numbers
                .extend([Sql::Int(number * 2), Sql::Int(number * 2 + 1)]);
            all.channels.extend([organic, paid]);
            for name in parts {
                all.names.push(Sql::Text(name));
                all.lines.push(Sql::Int(number));
            }
        }
        all
    }

    /// 0 for other names.
    fn line(&self, name: Sql) -> Sql {
        let (names, lines) = (self.names.clone(), self.lines.clone());
        func(
            "transform",
            [name, Sql::Array(names), Sql::Array(lines), Sql::Int(0)],
        )
    }

    /// The channel of a line, or NULL.
    fn channel(&self, line: Sql, paid: Sql) -> Sql {
        let number = infix("+", infix("*", line, Sql::Int(2)), paid);
        let found = func(
            "transform",
            [
                number,
                Sql::Array(self.numbers.clone()),
                Sql::Array(self.channels.clone()),
                Sql::Text(""),
            ],
        );
        func("nullIf", [found, Sql::Text("")])
    }
}

static SOURCES: LazyLock<Names> = LazyLock::new(|| Names::read("source"));
static MEDIUMS: LazyLock<Names> = LazyLock::new(|| Names::read("medium"));

/// A rule of the team, which comes before the others.
#[derive(Debug, Clone, Deserialize)]
pub struct ChannelRule {
    #[serde(default)]
    items: Vec<Condition>,
    #[serde(default)]
    combiner: String,
    channel_type: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Condition {
    key: String,
    op: String,
    #[serde(default)]
    value: Value,
}

/// The rules in the setting `modifiers` of a team. What cannot be read is left out.
pub fn channel_rules(modifiers: &Value) -> Vec<ChannelRule> {
    let rules = modifiers.get("customChannelTypeRules");
    let rules = rules.and_then(Value::as_array).into_iter().flatten();
    rules
        .filter_map(|rule| ChannelRule::deserialize(rule).ok())
        .collect()
}

/// What is known about the first page of a session. All can be NULL.
pub(crate) struct Entry {
    pub source: Sql,
    pub medium: Sql,
    pub campaign: Sql,
    pub domain: Sql,
    pub url: Sql,
    pub gclid: Sql,
    pub fbclid: Sql,
    pub gad_source: Sql,
}

fn text(value: Sql) -> Sql {
    func("ifNull", [value, Sql::Text("")])
}

/// Some SDKs send the word.
fn is_known(value: Sql) -> Sql {
    let nothing = Sql::Tuple(vec![Sql::Text(""), Sql::Text("null")]);
    infix("NOT IN", text(value), nothing)
}

fn any(list: Vec<Sql>) -> Sql {
    Sql::Infix("OR", list)
}

/// Calculates `values` once and hands them to `body`, however often that uses them. The
/// `name` is a fixed one, since the same column must be the same SQL each time.
fn bind<const N: usize>(
    shared: &mut Shared,
    name: &'static str,
    values: [Sql; N],
    body: impl FnOnce(&mut Shared, [Sql; N]) -> Sql,
) -> Sql {
    let one = Name::Fixed(name);
    let mut index = 0;
    let parts = [(); N].map(|()| {
        index += 1;
        func("tupleElement", [Sql::Name(one), Sql::Int(index)])
    });
    let body = Sql::Lambda(vec![one], Box::new(body(shared, parts)));
    let values = Sql::Array(vec![Sql::Tuple(values.into())]);
    func(
        "arrayElement",
        [func("arrayMap", [body, values]), Sql::Int(1)],
    )
}

fn condition(shared: &mut Shared, entry: &Entry, condition: &Condition) -> Option<Sql> {
    let value = match condition.key.as_str() {
        "utm_source" => text(entry.source.clone()),
        "utm_medium" => text(entry.medium.clone()),
        "utm_campaign" => text(entry.campaign.clone()),
        "referring_domain" => text(entry.domain.clone()),
        "url" => text(entry.url.clone()),
        "pathname" => func("path", [text(entry.url.clone())]),
        "hostname" => func("domain", [text(entry.url.clone())]),
        _ => return Some(Sql::Bool(false)),
    };
    match condition.op.as_str() {
        "is_set" => return Some(func("notEmpty", [value])),
        "is_not_set" => return Some(func("empty", [value])),
        _ => {}
    }
    let texts: Vec<&str> = match &condition.value {
        Value::Array(list) if list.is_empty() => return None,
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        one => one.as_str().into_iter().collect(),
    };
    let each = texts.iter().map(|wanted| {
        let not = |found| func("not", [found]);
        match condition.op.as_str() {
            "exact" => infix("=", value.clone(), shared.text(wanted)),
            "is_not" => infix("!=", value.clone(), shared.text(wanted)),
            "icontains" => func(
                "ilike",
                [value.clone(), shared.text(&format!("%{wanted}%"))],
            ),
            "not_icontains" => not(func(
                "ilike",
                [value.clone(), shared.text(&format!("%{wanted}%"))],
            )),
            "regex" => func("match", [value.clone(), shared.text(wanted)]),
            "not_regex" => not(func("match", [value.clone(), shared.text(wanted)])),
            _ => Sql::Bool(false),
        }
    });
    let mut each: Vec<Sql> = each.collect();
    match each.len() {
        0 => Some(Sql::Bool(false)),
        1 => each.pop(),
        _ => Some(any(each)),
    }
}

/// The kind of site that a domain is, such as `Organic Search`, as in PostHog's
/// `$virt_initial_referring_domain_type`. NULL for others.
pub(crate) fn domain_type(domain: Sql) -> Sql {
    let short = func("cutToFirstSignificantSubdomain", [text(domain.clone())]);
    let kind = |name| SOURCES.channel(SOURCES.line(name), Sql::Int(0));
    func(
        "if",
        [
            infix("=", text(domain.clone()), Sql::Text("$direct")),
            Sql::Text("$direct"),
            func("coalesce", [kind(text(domain)), kind(short)]),
        ],
    )
}

/// The channel as text. Never NULL.
pub(crate) fn channel_type(shared: &mut Shared, entry: Entry) -> Sql {
    let Entry {
        source,
        medium,
        campaign,
        domain,
        url,
        gclid,
        fbclid,
        gad_source,
    } = entry;
    let values = [
        source, medium, campaign, domain, url, gclid, fbclid, gad_source,
    ];
    bind(shared, "entry", values.map(text), |shared, values| {
        let [
            source,
            medium,
            campaign,
            domain,
            url,
            gclid,
            fbclid,
            gad_source,
        ] = values;
        let entry = Entry {
            source,
            medium,
            campaign,
            domain,
            url,
            gclid,
            fbclid,
            gad_source,
        };
        let word = |value: &Sql| {
            let known = [is_known(value.clone()), value.clone(), Sql::Text("")];
            func("lower", [func("if", known)])
        };
        let words = [
            &entry.source,
            &entry.medium,
            &entry.campaign,
            &entry.gad_source,
        ];
        let words = words.map(word);
        bind(
            shared,
            "words",
            words,
            |shared, [source, medium, campaign, gad]| {
                let short = |name: &Sql| func("cutToFirstSignificantSubdomain", [name.clone()]);
                let names = Sql::Array(vec![
                    source.clone(),
                    short(&source),
                    entry.domain.clone(),
                    short(&entry.domain),
                ]);
                let name = Name::Fixed("site");
                let line = Sql::Lambda(vec![name], Box::new(SOURCES.line(Sql::Name(name))));
                // The long list is in the statement only once.
                let lines = func("arrayMap", [line, names]);
                let is_paid = any(vec![
                    one_of(&medium, &["cpc", "cpm", "cpv", "cpa", "ppc", "retargeting"]),
                    func("startsWith", [medium.clone(), Sql::Text("paid")]),
                    is_known(entry.gclid.clone()),
                    func("notEmpty", [gad.clone()]),
                ]);
                let known = Known {
                    source,
                    medium,
                    campaign,
                    gad_source: gad,
                };
                bind(
                    shared,
                    "found",
                    [lines, is_paid],
                    |shared, [lines, is_paid]| named(shared, &entry, &known, &lines, &is_paid),
                )
            },
        )
    })
}

/// Texts in small letters, empty if they are not known.
struct Known {
    source: Sql,
    medium: Sql,
    campaign: Sql,
    gad_source: Sql,
}

fn one_of(value: &Sql, list: &[&'static str]) -> Sql {
    let list = list.iter().map(|text| Sql::Text(text)).collect();
    infix("IN", value.clone(), Sql::Tuple(list))
}

/// `lines` has those of the source, its short form, the domain and its short form.
fn named(shared: &mut Shared, entry: &Entry, known: &Known, lines: &Sql, is_paid: &Sql) -> Sql {
    let Known {
        source,
        medium,
        campaign,
        gad_source,
    } = known;
    let mut cases = vec![];
    for rule in &shared.env.channel_rules {
        let items = rule.items.iter();
        let items = items.filter_map(|item| condition(shared, entry, item));
        let mut items: Vec<Sql> = items.collect();
        let is_met = match items.len() {
            0 => Sql::Bool(true),
            1 => items.remove(0),
            _ if rule.combiner.eq_ignore_ascii_case("or") => any(items),
            _ => Sql::Infix("AND", items),
        };
        cases.extend([is_met, shared.text(&rule.channel_type)]);
    }

    let domain = &entry.domain;
    let from_facebook = is_known(entry.fbclid.clone());
    let campaign_is = |pattern| func("match", [campaign.clone(), Sql::Text(pattern)]);
    let filled = |value: &Sql| func("notEmpty", [value.clone()]);
    let equals = |value: &Sql, other| infix("=", value.clone(), Sql::Text(other));
    let is_direct = Sql::Infix(
        "AND",
        vec![
            equals(domain, "$direct"),
            equals(medium, ""),
            one_of(source, &["", "(direct)", "direct", "$direct"]),
            func("not", [from_facebook.clone()]),
            func("not", [is_paid.clone()]),
        ],
    );
    let either = |paid: &'static str, organic: &'static str| {
        func("if", [is_paid.clone(), Sql::Text(paid), Sql::Text(organic)])
    };
    let site = |index: i64| {
        let line = |index| func("arrayElement", [lines.clone(), Sql::Int(index)]);
        let found = infix("!=", line(index), Sql::Int(0));
        let line = func("if", [found, line(index), line(index + 1)]);
        SOURCES.channel(line, is_paid.clone())
    };
    let shopping = campaign_is("(([^a-df-z]|^)shop|shopping)");
    let shopping = func(
        "if",
        [
            shopping,
            either("Paid Shopping", "Organic Shopping"),
            Sql::Null,
        ],
    );
    let medium_line = MEDIUMS.line(medium.clone());
    let rest = func(
        "multiIf",
        [
            Sql::Infix("AND", vec![is_paid.clone(), equals(gad_source, "1")]),
            Sql::Text("Paid Search"),
            campaign_is("video"),
            either("Paid Video", "Organic Video"),
            Sql::Infix(
                "AND",
                vec![
                    func("not", [is_paid.clone()]),
                    func("endsWith", [medium.clone(), Sql::Text("push")]),
                ],
            ),
            Sql::Text("Push"),
            from_facebook,
            either("Paid Social", "Organic Social"),
            is_paid.clone(),
            Sql::Text("Paid Unknown"),
            equals(domain, "$direct"),
            Sql::Text("Direct"),
            filled(domain),
            Sql::Text("Referral"),
            Sql::Text("Unknown"),
        ],
    );
    let named = func(
        "coalesce",
        [
            site(1),
            shopping,
            MEDIUMS.channel(medium_line, is_paid.clone()),
            site(3),
            rest,
        ],
    );
    cases.extend([
        campaign_is("cross-network"),
        Sql::Text("Cross Network"),
        is_direct,
        Sql::Text("Direct"),
        named,
    ]);
    func("multiIf", cases)
}
