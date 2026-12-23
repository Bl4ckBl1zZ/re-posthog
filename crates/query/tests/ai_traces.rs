//! AI traces in PostHog's format, with numbers worked out by hand.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryEngine, QueryRequest, QueryResponse};
use app_core::testing;
use common::{context, engine_of, event, insert, person, with};
use serde_json::{Value, json};

struct Traces {
    engine: app_query::engine::Engine,
    team: TeamId,
}

impl Traces {
    async fn ask(&self, query: Value) -> Result<QueryResponse, ApiError> {
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        self.engine.run(self.team, request).await
    }

    async fn list(&self, more: Value) -> Vec<Value> {
        let query = with(
            json!({"kind": "TracesQuery",
                "dateRange": {"date_from": "2024-03-10", "date_to": "2024-03-10"}}),
            more,
        );
        let answer = self.ask(query).await.unwrap();
        answer.results.as_array().unwrap().clone()
    }

    async fn ids(&self, more: Value) -> Vec<String> {
        let list = self.list(more).await;
        list.iter()
            .map(|one| one["id"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn events(team: TeamId) -> Vec<Value> {
    let ai = |name: &str, who: &str, time: &str, trace: &str, more: Value| {
        let properties = with(json!({"$ai_trace_id": trace}), more);
        event(team, name, who, &format!("2024-03-{time}"), properties)
    };
    vec![
        with(
            ai(
                "$ai_generation",
                "ann",
                "10 10:00:02",
                "t1",
                json!({"$ai_parent_id": "span",
                "$ai_model": "gpt-4o", "$ai_input_tokens": 10, "$ai_output_tokens": "5",
                "$ai_input_cost_usd": 0.1, "$ai_output_cost_usd": 0.2, "$ai_total_cost_usd": 0.3,
                "$ai_latency": 1, "$ai_session_id": "chat", "$ai_tools_called": "a,b,a",
                "$ai_input": [{"role": "user", "content": "Where is 100% wool?"}]}),
            ),
            json!({"person_id": person(1), "group_0": "acme"}),
        ),
        ai(
            "$ai_span",
            "ann",
            "10 10:00:01",
            "t1",
            json!({"$ai_parent_id": "t1",
            "$ai_span_id": "span", "$ai_latency": 2, "$ai_span_name": "step"}),
        ),
        ai(
            "$ai_trace",
            "owner",
            "10 10:00:03",
            "t1",
            json!({"$ai_latency": 3.456,
            "$ai_span_name": "Answer", "$ai_input_state": {"q": 1}, "$ai_output_state": "done"}),
        ),
        ai(
            "$ai_feedback",
            "ann",
            "10 10:05:00",
            "t1",
            json!({"$ai_feedback_text": "Good"}),
        ),
        // Only calls, one with an error, and a cost of nothing.
        ai(
            "$ai_generation",
            "bob",
            "10 11:00:00",
            "t2",
            json!({"$ai_model": "claude",
            "$ai_latency": 1.5, "$ai_total_cost_usd": 0, "$ai_is_error": true}),
        ),
        ai(
            "$ai_generation",
            "bob",
            "10 11:00:01",
            "t2",
            json!({"$ai_model": "claude",
            "$ai_latency": 0.5, "ai_support_impersonated": true}),
        ),
        // Begins the day before and goes on into the range.
        ai(
            "$ai_generation",
            "cat",
            "09 23:55:00",
            "t3",
            json!({"$ai_model": "claude"}),
        ),
        ai(
            "$ai_generation",
            "cat",
            "10 00:01:00",
            "t3",
            json!({"$ai_model": "claude"}),
        ),
        ai(
            "$ai_generation",
            "dan",
            "12 12:00:00",
            "late",
            json!({"$ai_session_id": "chat"}),
        ),
        ai("$ai_generation", "dan", "10 12:00:00", "", json!({})),
        ai("$pageview", "dan", "10 12:00:00", "page", json!({})),
    ]
}

async fn start() -> Traces {
    let context = context().await;
    let team = testing::new_team(&context).await;
    let other = testing::new_team(&context).await;
    insert(&context.clickhouse, "events", &events(team.id)).await;
    let foreign = event(
        other.id,
        "$ai_generation",
        "eve",
        "2024-03-10 10:00:00",
        json!({"$ai_trace_id": "foreign"}),
    );
    let same = event(
        other.id,
        "$ai_generation",
        "eve",
        "2024-03-10 10:00:00",
        json!({"$ai_trace_id": "t1", "$ai_total_cost_usd": 99}),
    );
    insert(&context.clickhouse, "events", &[foreign, same]).await;
    Traces {
        engine: engine_of(&context, &team),
        team: team.id,
    }
}

#[tokio::test]
async fn a_list_of_traces() {
    let traces = start().await;
    let list = traces.list(json!({})).await;
    let ids: Vec<_> = list.iter().map(|one| one["id"].clone()).collect();
    assert_eq!(
        ids,
        ["t2", "t1", "t3"],
        "newest first, and only of this project"
    );
    let (calls, full) = (&list[0], &list[1]);
    let events = full["events"].as_array().unwrap();
    assert_eq!(
        events.len(),
        2,
        "only what is directly below the trace, and feedback"
    );
    assert_eq!(events[0]["event"], "$ai_span");
    assert_eq!(events[0]["properties"]["$ai_latency"], 2);
    assert!(
        events[0]["createdAt"]
            .as_str()
            .unwrap()
            .starts_with("2024-03-10T10:00:01")
    );
    let mut full = full.clone();
    full["events"] = Value::Null;
    full["createdAt"] = Value::Null;
    assert_eq!(
        full,
        json!({"id": "t1", "aiSessionId": "chat", "createdAt": null,
        "distinctId": "owner", "totalLatency": 3.46, "inputTokens": 10, "outputTokens": 5,
        "inputCost": 0.1, "outputCost": 0.2, "totalCost": 0.3, "inputState": {"q": 1},
        "outputState": "done", "traceName": "Answer", "errorCount": 0, "isSupportTrace": false,
        "tools": ["a", "b"], "events": null})
    );
    assert_eq!(
        (&calls["totalLatency"], &calls["totalCost"]),
        (&json!(2.0), &json!(0.0))
    );
    assert_eq!(
        (&calls["errorCount"], &calls["isSupportTrace"]),
        (&json!(1), &json!(true))
    );
    assert!(calls.get("inputTokens").is_none(), "nobody said how many");
}

#[tokio::test]
async fn filters_and_pages() {
    let traces = start().await;
    let model =
        json!([{"key": "$ai_model", "value": ["gpt-4o"], "operator": "exact", "type": "event"}]);
    for (more, expected) in [
        (json!({"properties": model}), vec!["t1"]),
        (json!({"searchTerm": "100% WOOL"}), vec!["t1"]),
        (json!({"searchTerm": "100_wool"}), vec![]),
        (json!({"personId": person(1)}), vec!["t1"]),
        (json!({"groupKey": "acme", "groupTypeIndex": 0}), vec!["t1"]),
        (json!({"filterSupportTraces": true, "limit": 1}), vec!["t2"]),
        (json!({"limit": 1, "offset": 1}), vec!["t1"]),
        (
            json!({"dateRange": {"date_from": "2023-01-01", "date_to": "2023-01-02"}}),
            vec![],
        ),
    ] {
        assert_eq!(traces.ids(more.clone()).await, expected, "{more}");
    }
    let mut random = traces.ids(json!({"randomOrder": true})).await;
    random.sort();
    assert_eq!(random, ["t1", "t2", "t3"]);
    let page = json!({"kind": "TracesQuery", "limit": 2, "dateRange": {"date_from": "all"}});
    let page = traces.ask(page).await.unwrap();
    assert!(page.has_more);
    assert_eq!(page.more["limit"], 2);
    for wrong in [
        json!({"kind": "TracesQuery", "dateRange": {"date_from": "someday"}}),
        json!({"kind": "TracesQuery", "personId": "x' OR 1"}),
        json!({"kind": "TracesQuery", "groupKey": "a", "groupTypeIndex": 9}),
        json!({"kind": "TraceQuery"}),
        json!({"kind": "SessionQuery", "sessionId": ""}),
    ] {
        let error = traces.ask(wrong.clone()).await;
        assert!(matches!(error, Err(ApiError::Invalid { .. })), "{wrong}");
    }
}

#[tokio::test]
async fn one_trace_and_one_session() {
    let traces = start().await;
    let ask = |id: &str, more: Value| {
        let query =
            json!({"kind": "TraceQuery", "traceId": id, "dateRange": {"date_from": "2024-03-10"}});
        traces.ask(with(query, more))
    };
    let one = ask("t1", json!({})).await.unwrap();
    assert!(!one.has_more);
    let events = one.results[0]["events"].as_array().unwrap().clone();
    let names: Vec<_> = events.iter().map(|event| event["event"].clone()).collect();
    assert_eq!(names, ["$ai_span", "$ai_generation", "$ai_feedback"]);
    assert_eq!(
        events[1]["properties"]["$ai_output_tokens"], 5,
        "a number again"
    );
    let cut = ask("t1", json!({"eventsLimit": 1})).await.unwrap();
    assert!(cut.has_more && cut.results[0]["events"].as_array().unwrap().len() == 1);
    for unknown in ["foreign", "nothing"] {
        assert_eq!(
            ask(unknown, json!({})).await.unwrap().results,
            json!([]),
            "{unknown}"
        );
    }
    let session = json!({"kind": "SessionQuery", "sessionId": "chat", "dateRange": {"date_from": "2024-03-01"}});
    let session = traces.ask(session).await.unwrap().results;
    let ids: Vec<_> = session
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["id"].clone())
        .collect();
    assert_eq!(ids, ["late", "t1"]);
    assert_eq!(
        session[1]["events"].as_array().unwrap().len(),
        3,
        "all of them"
    );
}
