//! Functions of PostHog that stand for a longer expression.

use super::ast::{Call, Constant, Expr, ExprKind, Query};
use super::build::{call, expr_template, field, query_template, tuple};
use super::error::{Error, Result, Span};

/// The expression for a call, or `None` if it is none of these functions.
pub(crate) fn expand(call: &Call, span: Span) -> Result<Option<Expr>> {
    let args = call.args.as_slice();
    let made = match call.name.as_str() {
        "getSurveyResponse" => survey_response(args),
        "uniqueSurveySubmissionsFilter" => survey_submissions(args),
        "argMinMerge" => match args {
            [value] => match first_of_recording(value) {
                Some(made) => Ok(made),
                None => return Ok(None),
            },
            _ => return Ok(None),
        },
        "sparkline" => match args {
            [data] => Ok(tag("Sparkline", [("data", data.clone())])),
            _ => Err("`sparkline` takes 1 argument."),
        },
        "recordingButton" => match args {
            [session] | [session, _] => {
                Ok(tag("RecordingButton", [("sessionId", session.clone())]))
            }
            _ => Err("`recordingButton` takes the id of a session."),
        },
        _ => return Ok(None),
    };
    let mut made = made.map_err(|message| Error::new(message, span))?;
    // Mistakes are shown at the call.
    made.visit_mut(&mut |expr| {
        expr.span = span;
        Ok(())
    })?;
    Ok(Some(made))
}

/// In PostHog's table of recordings these are unfinished aggregates, one for each upload.
/// Here they are values of the whole recording, so the first one is that of the first.
fn first_of_recording(value: &Expr) -> Option<Expr> {
    let ExprKind::Field(chain) = &value.kind else {
        return None;
    };
    let (last, table) = chain.split_last()?;
    if !["first_url", "snapshot_source"].contains(&last.as_str()) {
        return None;
    }
    let time = table.iter().cloned().chain(["min_first_timestamp".into()]);
    Some(call("argMin", [value.clone(), field(time)]))
}

/// PostHog's own table for events of AI observability.
pub(crate) const AI_EVENTS: [&str; 2] = ["posthog.ai_events", "ai_events"];

/// The same from `events`, which has all of it here.
pub(crate) fn ai_events() -> Result<Query> {
    const TEXTS: &str = "trace_id session_id parent_id span_id span_type generation_id \
        experiment_id span_name trace_name prompt_name model provider framework error \
        error_type error_normalized input output output_choices input_state output_state tools";
    const NUMBERS: &str = "total_tokens input_tokens output_tokens reasoning_tokens \
        cache_read_input_tokens cache_creation_input_tokens web_search_count input_cost_usd \
        output_cost_usd total_cost_usd request_cost_usd web_search_cost_usd latency \
        time_to_first_token";
    let texts = TEXTS.split_whitespace();
    let texts = texts.map(|name| format!("toString(properties.$ai_{name}) AS {name}"));
    let numbers = NUMBERS.split_whitespace();
    let numbers = numbers.map(|name| format!("toFloat(properties.$ai_{name}) AS {name}"));
    let columns: Vec<String> = texts.chain(numbers).collect();
    let text = format!(
        "SELECT uuid, event, timestamp, distinct_id, person_id, properties, {}, \
         toBool(ifNull(toString(properties.$ai_is_error) IN ('true', '1'), false)) AS is_error \
         FROM events WHERE event IN ('$ai_generation', '$ai_span', '$ai_trace', '$ai_embedding', \
         '$ai_metric', '$ai_feedback', '$ai_evaluation')",
        columns.join(", ")
    );
    query_template(&text, &[])
}

/// PostHog's tables of who has which distinct id. Here the events say it, so ids without an
/// event are missing.
pub(crate) const DISTINCT_IDS: [&str; 2] = ["person_distinct_ids", "raw_person_distinct_ids"];

pub(crate) fn distinct_ids() -> Result<Query> {
    query_template(
        "SELECT distinct_id, argMax(person_id, timestamp) AS person_id, 0 AS is_deleted, \
         1 AS version FROM events GROUP BY distinct_id",
        &[],
    )
}

type Made = std::result::Result<Expr, &'static str>;

fn tag<const N: usize>(name: &str, attributes: [(&str, Expr); N]) -> Expr {
    let start = ["__hx_tag".into(), name.into()];
    let attributes = attributes.map(|(name, value)| [name.into(), value]);
    tuple(start.into_iter().chain(attributes.into_iter().flatten()))
}

fn constant(expr: Option<&Expr>) -> Option<&Constant> {
    match &expr?.kind {
        ExprKind::Constant(constant) => Some(constant),
        _ => None,
    }
}

fn template(text: &str, values: &[(&str, Expr)]) -> Made {
    expr_template(text, values).map_err(|_| "This function cannot be used.")
}

/// `getSurveyResponse(0)`, `getSurveyResponse(0, 'id of the question')`, and with `true`
/// for questions with several answers. New SDKs name an answer by the id of its question,
/// and old ones by its position.
fn survey_response(args: &[Expr]) -> Made {
    let position = match constant(args.first()) {
        Some(Constant::Int(number)) => Some(*number),
        Some(Constant::String(text)) => text.parse().ok(),
        _ => None,
    };
    let position = position.filter(|position| (0..1000).contains(position));
    let position = position.ok_or("`getSurveyResponse` needs the position of a question.")?;
    if args.len() > 3 {
        return Err("`getSurveyResponse` takes 1 to 3 arguments.");
    }
    let old = match position {
        0 => "$survey_response".to_owned(),
        position => format!("$survey_response_{position}"),
    };
    let new = match constant(args.get(1)) {
        Some(Constant::String(id)) if !id.is_empty() => format!("$survey_response_{id}").into(),
        _ => template(
            "concat('$survey_response_', JSONExtractString(properties, '$survey_questions', {n}, 'id'))",
            &[("n", (position + 1).into())],
        )?,
    };
    let keys = [("new", new), ("old", old.as_str().into())];
    match constant(args.get(2)) {
        Some(Constant::Bool(true) | Constant::Int(1)) => template(
            "arrayConcat(JSONExtractArrayRaw(properties, {new}), \
             if(length(JSONExtractArrayRaw(properties, {new})) > 0, [], \
             JSONExtractArrayRaw(properties, {old})))",
            &keys,
        ),
        _ => template(
            "coalesce(nullIf(JSONExtractString(properties, {new}), ''), \
             nullIf(JSONExtractString(properties, {old}), ''))",
            &keys,
        ),
    }
}

/// `uniqueSurveySubmissionsFilter('id of the survey')`, also with a start and an end. SDKs
/// send an event for each answer, and the last one of a submission has all of them.
fn survey_submissions(args: &[Expr]) -> Made {
    let survey = match constant(args.first()) {
        Some(Constant::String(_)) => args[0].clone(),
        _ => return Err("`uniqueSurveySubmissionsFilter` needs the id of a survey."),
    };
    let mut values = vec![("survey", survey)];
    let mut dates = String::new();
    for (arg, name, condition) in [
        (args.get(1), "start", " AND timestamp >= {start}"),
        (args.get(2), "end", " AND timestamp <= {end}"),
    ] {
        let Some(arg) = arg else { continue };
        if constant(Some(arg)).is_none() {
            return Err("The dates of `uniqueSurveySubmissionsFilter` must be constants.");
        }
        dates.push_str(condition);
        values.push((name, arg.clone()));
    }
    let text = format!(
        "uuid IN (SELECT argMax(uuid, timestamp) FROM events \
         WHERE event = 'survey sent' AND properties.$survey_id = {{survey}}{dates} \
         GROUP BY if(coalesce(properties.$survey_submission_id, '') = '', toString(uuid), \
         properties.$survey_submission_id))"
    );
    template(&text, &values)
}
