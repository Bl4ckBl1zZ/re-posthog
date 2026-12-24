# Experiments

`crates/experiments` compares the variants of a feature flag, with the paths, shapes and numbers of
PostHog. The statistics are compared with PostHog's own code for 759 cases (`tests/statistics.json`),
and funnels with its function for funnels (`tests/funnels.json`).

| Part | Where |
|---|---|
| Exposures and what each variant did, as HogQL | `query.rs` |
| Tests: Bayesian, Welch, sequential, CUPED, ratios, quantiles | `statistics.rs` |
| `ExperimentQuery`, `ExperimentExposureQuery` | `results.rs`, asked for like any query |
| Results day by day | `history.rs`: a job stores the last whole day for the first 60 days, `recalculate_timeseries` calculates all days |
| Sample size and running time | `planning.rs` |
| What may be wrong | `health.rs`: settings at `/health`, people with the query for exposures |
| Two changes at once | `merge.rs` |
| Mails when a metric becomes significant | `messages.rs`, once for each metric and variant, to those in `notify_user_ids` |

Everything that changes the flag happens in the transaction that changes the experiment.

- **Frozen**: every condition of the flag also asks for a static cohort with the people who take part. Like
  PostHog this needs persons: it is refused if more than 5% of them are anonymous, or above 200,000.
- **`has_experiment`** in the answers for SDKs is true for each flag that an experiment uses, also a draft or
  one that has ended. SDKs send it along as `$feature_flag_has_experiment`.
- **Web experiments** cannot be made here, since that needs PostHog's toolbar. Those that were copied go
  to posthog-js, which applies them with `disable_web_experiments: false`.
- **Funnels**: an event counts for one step, also when it fits several, and the event that shows the variant
  is not a step as well. The same step twice needs two events. In an unordered funnel an event goes to the
  step that has waited the longest.

## Known gaps

- Data warehouse sources, for metrics and for exposures.
- Experiments on a rule of a flag. `migrate copy` brings them and says that they count everybody who got a
  variant of the flag.
- Metrics of the first kinds (`ExperimentTrendsQuery`, `ExperimentFunnelsQuery`) give no results, as in PostHog. The
  page says so and offers to replace them. `migrate copy` converts what it can and keeps the old definition in
  `converted_from`, which does not change a result.
- `metrics_recalculation`: our page asks for each metric itself.
- `running_time_target`, `setup_context`, sessions of an experiment, prompts and clean-up tasks.
- Health checks of changes to the flag since the launch, of metrics at zero in all variants, of significance
  that comes too early, and of a difference from before the start.
- The days of earlier settings are not shown. After a change, calculate them again.
- `formatted_results` of the time series, a text for language models.
