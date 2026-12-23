import { Link } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { type AnyMetric, experimentQuery } from '@/features/experiments/api'
import { isOld, metricName } from '@/features/experiments/metric'
import { MetricResults, OldMetricNote } from '@/features/experiments/metric-results'
import { StatusBadge } from '@/features/experiments/status'
import { responsesQuery, statsQuery, surveyQuery, type SurveyResponse } from '@/features/surveys/api'
import { Tile } from '@/features/surveys/results'
import { formatDateTime, formatNumber, plural } from '@/lib/format'

import { checkKnown, orGone, WidgetFrame, WidgetProblem, type WidgetProps } from './frame'
import { readExperimentResults, readSurvey } from './settings'

const MORE = 'rounded-sm text-accent hover:underline'
/** Of each kind, as in PostHog: each one is a query. */
const METRICS = 3

export function ExperimentResultsWidget(props: WidgetProps) {
  const { teamId, settings } = props
  return (
    <WidgetFrame
      {...props}
      load={async (client) => {
        const { value, unknown } = readExperimentResults(settings)
        checkKnown(unknown)
        if (value === undefined) throw new WidgetProblem('No experiment is chosen', 'Nobody has said yet which one this widget shows.')
        return client.fetchQuery({ ...experimentQuery(teamId, value), retry: false }).catch(orGone('This experiment does not exist'))
      }}
      more={({ id }) => (
        <Link to="/project/$teamId/experiments/$experimentId" params={{ teamId, experimentId: String(id) }} className={MORE}>
          Open experiment
        </Link>
      )}
    >
      {(experiment) => {
        const of = (role: 'primary' | 'secondary', own: AnyMetric[]) => [
          ...own,
          ...experiment.saved_metrics.filter(({ metadata }) => metadata.type === role).map(({ query, name }) => ({ ...query, name: query.name || name })),
        ]
        const sections = [
          { title: 'Primary metrics', metrics: of('primary', experiment.metrics) },
          { title: 'Secondary metrics', metrics: of('secondary', experiment.metrics_secondary) },
        ]
        const hidden = sections.reduce((sum, { metrics }) => sum + Math.max(0, metrics.length - METRICS), 0)
        return (
          <div className="flex flex-col gap-3 pb-3">
            <p className="flex flex-wrap items-center gap-2 px-4 pt-2">
              <span className="font-medium wrap-anywhere">{experiment.name}</span>
              <StatusBadge experiment={experiment} />
            </p>
            {experiment.start_date === null ? (
              <EmptyState title="Not started">Results are here once the experiment runs.</EmptyState>
            ) : sections.every(({ metrics }) => metrics.length === 0) ? (
              <EmptyState title="No metrics">Add one on the page of the experiment.</EmptyState>
            ) : (
              sections.map(({ title, metrics }) =>
                metrics.slice(0, METRICS).map((metric, index) => (
                  <section key={`${title} ${metric.uuid ?? index}`} aria-label={metricName(metric)}>
                    <h3 className="px-4 text-xs text-muted">
                      {title === 'Primary metrics' ? 'Primary' : 'Secondary'} · <span className="font-medium text-text">{metricName(metric)}</span>
                    </h3>
                    {isOld(metric) ? <OldMetricNote /> : <MetricResults experiment={experiment} metric={metric} />}
                  </section>
                )),
              )
            )}
            {hidden > 0 && <p className="px-4 text-muted">{plural(hidden, 'more metric')} on the page of the experiment.</p>}
          </div>
        )
      }}
    </WidgetFrame>
  )
}

export function SurveyResultsWidget(props: WidgetProps) {
  const { teamId, settings } = props
  const { team } = useCurrentProject()
  return (
    <WidgetFrame
      {...props}
      load={async (client) => {
        const { value, unknown } = readSurvey(settings)
        checkKnown(unknown)
        if (value.id === undefined) throw new WidgetProblem('No survey is chosen', 'Nobody has said yet which one this widget shows.')
        const { id: survey, from: date_from, limit } = value
        const found = await client.fetchQuery({ ...surveyQuery(teamId, survey), retry: false }).catch(orGone('This survey does not exist'))
        const filter = { date_from, date_to: null }
        const [stats, responses] = await Promise.all([
          client.fetchQuery({ ...statsQuery(teamId, survey, filter), retry: false }),
          client.fetchQuery({ ...responsesQuery(teamId, survey, { ...filter, limit, exclude_archived: true }), retry: false }),
        ])
        return { survey: found, stats, responses: responses.results }
      }}
      more={({ survey }) => (
        <Link to="/project/$teamId/surveys/$surveyId" params={{ teamId, surveyId: survey.id }} className={MORE}>
          Open survey
        </Link>
      )}
    >
      {({ survey, stats: { stats, rates }, responses }) => {
        const columns: Column<SurveyResponse>[] = [
          { id: 'time', header: `Time (${team.timezone})`, cell: (row) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(row.submitted_at, team.timezone)}</span> },
          { id: 'person', header: 'Distinct ID', belowOnPhone: true, cell: (row) => <span className="font-mono text-xs wrap-anywhere">{row.distinct_id}</span> },
          {
            id: 'answers',
            header: 'Answers',
            belowOnPhone: true,
            cell: (row) => <span className="wrap-anywhere">{row.answers.map(({ answer }) => [answer].flat().join(', ')).filter((answer) => answer !== '').join(' · ') || '–'}</span>,
          },
        ]
        return (
          <div className="flex flex-col gap-3 pt-2">
            <p className="px-4 font-medium wrap-anywhere">{survey.name}</p>
            <dl className="grid grid-cols-2 gap-2 px-3 sm:grid-cols-4">
              <Tile label="Shown">{formatNumber(stats['survey shown'].total_count)}</Tile>
              <Tile label="Responses">{formatNumber(stats['survey sent'].total_count)}</Tile>
              <Tile label="Response rate">{rates.response_rate}%</Tile>
              <Tile label="Dismissed">{formatNumber(stats['survey dismissed'].total_count)}</Tile>
            </dl>
            <DataTable
              label={`Responses to ${survey.name}`}
              columns={columns}
              rows={responses}
              rowKey={({ uuid }) => uuid}
              empty={<EmptyState title="No responses">{survey.start_date === null ? 'Launch the survey to get responses.' : 'There are none in this time.'}</EmptyState>}
            />
          </div>
        )
      }}
    </WidgetFrame>
  )
}
