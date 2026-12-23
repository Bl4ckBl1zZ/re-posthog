//! `properties.$virt_is_bot` and its relatives: whether a program sent an event, by its user
//! agent. PostHog also knows the networks of some crawlers, and rules of the project.

use std::sync::LazyLock;

use super::sql::{Sql, func, infix};
use super::types::{Base, Type};

/// Pattern, name, category, type and operator, from PostHog's `bot_definitions.py` (MIT).
const BOTS: &str = include_str!("bots.txt");

/// `$lib` of SDKs that send no user agent, so that its absence says nothing.
const WITHOUT_AGENT: [&str; 26] = [
    "posthog-node",
    "posthog-node-mcp",
    "posthog-edge",
    "posthog-convex",
    "posthog-python",
    "posthog-python-mcp",
    "posthog-ruby",
    "posthog-rails",
    "posthog-go",
    "posthog-php",
    "posthog-laravel",
    "posthog-java",
    "posthog-server",
    "posthog-dotnet",
    "posthog-aspnetcore",
    "posthog-elixir",
    "posthog-rs",
    "posthog-rs-ffi",
    "posthog-electron",
    "posthog-roblox",
    "posthog-ios",
    "posthog-android",
    "posthog-react-native",
    "posthog-flutter",
    "posthog-kmp",
    "posthog-unity",
];

/// The parts of the lines.
static PARTS: LazyLock<[Vec<Sql>; 5]> = LazyLock::new(|| {
    [0, 1, 2, 3, 4].map(|index| {
        let lines = BOTS.lines();
        let part = lines.map(|line| line.split('\t').nth(index).unwrap_or_default());
        part.map(Sql::Text).collect()
    })
});

/// Functions that say the same about any user agent. A second argument, the address, is not
/// looked at.
pub(crate) fn function(name: &str) -> Option<&'static str> {
    Some(match name {
        "isLikelyBot" | "__preview_isBot" => "$virt_is_bot",
        "getBotName" | "__preview_getBotName" => "$virt_bot_name",
        "getBotOperator" | "__preview_getBotOperator" => "$virt_bot_operator",
        "getBotType" | "__preview_getBotType" => "$virt_bot_type",
        "getTrafficType" | "__preview_getTrafficType" => "$virt_traffic_type",
        "getTrafficCategory" | "__preview_getTrafficCategory" => "$virt_traffic_category",
        _ => return None,
    })
}

/// The value of a property that is made from others, or `None` if it is a usual one.
pub(crate) fn virtual_property(name: &str, agent: &Sql, lib: &Sql) -> Option<(Sql, Type)> {
    // Which part, and the texts for people and for events without a user agent.
    let label = match name {
        "$virt_is_bot" => None,
        "$virt_bot_name" => Some((1, "", "")),
        "$virt_traffic_category" => Some((2, "regular", "no_user_agent")),
        "$virt_traffic_type" => Some((3, "Regular", "Automation")),
        "$virt_bot_operator" => Some((4, "", "")),
        // Of `getBotType`.
        "$virt_bot_type" => Some((2, "", "no_user_agent")),
        _ => return None,
    };
    let text = |value: &Sql| func("ifNull", [value.clone(), Sql::Text("")]);
    let agent = text(agent);
    let sdks = Sql::Tuple(WITHOUT_AGENT.map(Sql::Text).into());
    let last = i64::try_from(PARTS[0].len()).unwrap_or(0) + 1;
    let missing = func(
        "if",
        [infix("IN", text(lib), sdks), Sql::Int(0), Sql::Int(last)],
    );
    let patterns = Sql::Array(PARTS[0].clone());
    // 0 for people, then the bots, then no user agent.
    let line = func(
        "if",
        [
            func("empty", [agent.clone()]),
            missing,
            func("multiMatchAnyIndex", [agent, patterns]),
        ],
    );
    let Some((part, person, unknown)) = label else {
        let is_bot = func("toBool", [infix("!=", line, Sql::Int(0))]);
        return Some((is_bot, Type::new(Base::Bool)));
    };
    let mut labels = vec![Sql::Text(person)];
    labels.extend(PARTS[part].iter().cloned());
    labels.push(Sql::Text(unknown));
    let line = infix("+", line, Sql::Int(1));
    let label = func("arrayElement", [Sql::Array(labels), line]);
    Some((label, Type::new(Base::String)))
}
