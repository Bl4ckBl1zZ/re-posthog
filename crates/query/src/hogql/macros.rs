//! Functions of PostHog that stand for a longer expression.

use super::ast::{Call, Constant, Expr, ExprKind};
use super::build::{expr_template, tuple};
use super::error::{Error, Result, Span};

/// The expression for a call, or `None` if it is none of these functions.
pub(crate) fn expand(call: &Call, span: Span) -> Result<Option<Expr>> {
    let args = call.args.as_slice();
    let made = match call.name.as_str() {
        "getSurveyResponse" => survey_response(args),
        "uniqueSurveySubmissionsFilter" => survey_submissions(args),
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
        Some(Constant::String(id)) if !id.is_empty() => {
            format!("$survey_response_{id}").into()
        }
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
