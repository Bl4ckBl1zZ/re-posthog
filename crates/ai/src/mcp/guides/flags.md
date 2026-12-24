# Feature flags and experiments

A flag has **conditions** (`filters.groups`). A person gets the flag if one of them fits:

```json
{"groups": [{"properties": [{"key": "email", "value": "@example.com", "operator": "icontains", "type": "person"}],
             "rollout_percentage": 50}]}
```

`update-feature-flag` replaces all of `filters`, so read the flag first and send everything back.
Variants stand in `filters.multivariate.variants` and add up to 100. Payloads stand in
`filters.payloads`, by variant or `"true"`.

`feature-flags-test-evaluation-create` says what one person gets, and why.
`feature-flags-user-blast-radius-create` says how many people a condition fits. Look at both before
you open a flag to more people: a change counts within seconds.

An experiment: `experiment-create` (a draft with its flag), `experiment-launch`,
`experiment-results-get`, `experiment-end` with a conclusion, `experiment-ship-variant`. The
control must be a variant with the key `control`. Results count for something once the experiment has run
its time (`experiment-calculate-running-time`); do not stop at the first good day.
