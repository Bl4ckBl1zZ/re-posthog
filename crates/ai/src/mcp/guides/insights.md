# Insights and dashboards

An insight is a saved query. Try it with a `query-…` tool, and then save it with `insight-create`:

```json
{
  "name": "Sign-ups per week",
  "query": {
    "kind": "InsightVizNode",
    "source": {
      "kind": "TrendsQuery",
      "series": [{"kind": "EventsNode", "event": "signed_up", "math": "dau"}],
      "interval": "week",
      "dateRange": {"date_from": "-90d"},
      "filterTestAccounts": true
    }
  }
}
```

- For HogQL the query is `{"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery", "query": "…"}}`.
- `math` counts events (`total`), people (`dau`), sessions (`unique_session`), or a number in
  `math_property` with `sum`, `avg`, `median`, `p90`, `min` and `max`.
- Filters: `{"key": "plan", "value": ["pro"], "operator": "exact", "type": "person"}`. Operators:
  `exact`, `is_not`, `icontains`, `not_icontains`, `regex`, `gt`, `lt`, `is_set`, `is_not_set`.
- `dashboards` in `insight-create` and `insight-update` are the ids of all dashboards that it is on.
  `insight-update` replaces that list.
- `insight-query` and `dashboard-insights-run` calculate anew. `insight-get` gives what is kept.
