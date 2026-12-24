# Start here

A **project** has its own events, people and settings. Each tool takes `project_id`. Without it the
tool uses, in this order: the project in the address of the server (`/mcp?project_id=1`), the one
chosen when the app was connected, or the only project there is. If none of these fits, the error
lists the projects. Nothing is remembered from one call to the next.

| Question | Tool |
| --- | --- |
| Which events and properties are there? | `read-data-schema` |
| How many, how often, over time? | `query-trends` |
| Where do people drop out? | `query-funnel` |
| Do they come back? | `query-retention` |
| Anything else about events, people or sessions | `execute-sql` |
| What did somebody save already? | `insights-list`, `dashboards-get-all`, `entity-search` |
| What is broken? | `query-error-tracking-issues-list`, then `query-error-tracking-issue-events` |
| Who gets a feature? | `feature-flag-get-definition-by-key`, `feature-flags-test-evaluation-create` |
| What did one user do? | `persons-list`, then `execute-sql` on `events` with their `person_id` |
| What do AI calls cost? | `get-llm-total-costs-for-project`, `query-llm-traces-list` |

`exec` reaches every tool: `search survey`, `info survey-create`,
`call survey-create {"name": "…", "questions": […]}`.

Numbers without a time range, or with test users in them, mislead. Say which range you used, and
set `filterTestAccounts` when the question is about real users.
