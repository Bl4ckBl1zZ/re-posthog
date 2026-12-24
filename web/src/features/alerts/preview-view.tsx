import type { ReactNode } from 'react'

import { describeRun, type QueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { type GoalLine, type Interval, TimeSeriesChart, type TrendResult } from '@/charts'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Skeleton } from '@/components/states'
import { formatNumber, plural } from '@/lib/format'

import type { InsightFacts } from './insight-facts'
import { previewOf } from './preview'
import { type AlertValues, boundsOf, isRelative } from './values'

const round = (value: number) => Number(value.toPrecision(6))

function Note({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-24 flex-col items-center justify-center gap-2 rounded-md border border-dashed border-line p-3 text-center text-muted">
      {children}
    </div>
  )
}

/** The values that the alert watches with its limits, while somebody fills in the form. */
export function AlertPreview({ run, values, facts }: { run: QueryRun; values: AlertValues; facts: InsightFacts }) {
  const { team } = useCurrentProject()
  const { data, error, refresh } = run
  if (!data) {
    return (
      <Frame>
        {error ? (
          <Note>
            <span>The preview could not be calculated: {error.message}</span>
            <Button size="sm" onClick={refresh}>
              Try again
            </Button>
          </Note>
        ) : (
          <div role="status">
            <span className="sr-only">{describeRun(run)}</span>
            <Skeleton className="h-24 w-full" />
          </div>
        )}
      </Frame>
    )
  }
  const preview = previewOf(data, values, facts)
  const { lines, judged, breaching, fired, periods, isPercent, hasLimits } = preview
  const isDetector = values.mode === 'detector'
  const show = (value: number) => `${formatNumber(round(value))}${isPercent ? '%' : ''}`
  const latest = judged.length === 1 ? judged[0]! : null
  const badge = latest && (
    <Badge>
      {isRelative(values) && !isDetector ? 'Latest change: ' : 'Latest: '}
      <strong>{show(latest.value)}</strong>
    </Badge>
  )
  if (!isDetector && !hasLimits) {
    return (
      <Frame badge={badge}>
        <Note>Set less than or more than to preview this alert.</Note>
      </Frame>
    )
  }
  if (judged.length === 0) {
    const isShort = facts.isOverTime && data.results !== null && Array.isArray(data.results) && data.results.length > 0 && periods === 0
    return (
      <Frame>
        <Note>
          {isShort
            ? 'The time of the insight is too short to preview this. The alert loads more when it runs.'
            : facts.kind === 'HogQLQuery' && values.column === ''
              ? 'Choose the column to watch.'
              : 'There is no data to preview.'}
        </Note>
      </Frame>
    )
  }
  const verdict = !isDetector && (
    <p className="flex flex-wrap items-center gap-2">
      <Badge tone={breaching.length > 0 ? 'danger' : 'success'}>{breaching.length > 0 ? 'Would fire' : 'Would not fire'}</Badge>
      <span className="text-muted">
        {facts.isOverTime
          ? `It would have fired in ${formatNumber(fired)} of the ${plural(periods, 'period')} shown.`
          : latest
            ? `The value is now ${show(latest.value)}.`
            : `${formatNumber(breaching.length)} of ${plural(judged.length, 'value')} would fire${
                breaching.length === 0
                  ? '.'
                  : `: ${breaching
                      .slice(0, 5)
                      .map(({ label, value }) => `${label} (${show(value)})`)
                      .join(', ')}${breaching.length > 5 ? ` and ${formatNumber(breaching.length - 5)} more` : ''}`
              }`}
      </span>
    </p>
  )
  if (!facts.isOverTime) return <Frame badge={badge}>{verdict || <Note>Simulate the detector below to see what it would find.</Note>}</Frame>
  const { lower, upper } = boundsOf(values)
  const goalLines: GoalLine[] = isDetector
    ? []
    : [
        ...(upper === null ? [] : [{ label: 'More than', value: upper }]),
        ...(lower === null ? [] : [{ label: 'Less than', value: lower }]),
      ]
  const results = lines.map(
    ({ label, days, values: data }, order): TrendResult => ({ label, days, data, order, count: 0 }),
  )
  return (
    <Frame title={facts.hasBreakdown ? 'All breakdown values' : 'Preview'} badge={badge}>
      <TimeSeriesChart
        title="Preview of the alert"
        results={results}
        interval={facts.interval as Interval}
        timezone={team.timezone}
        goalLines={goalLines}
        height={110}
        legend={false}
        toolbar={false}
        {...(isPercent && { format: { kind: 'percentage' as const } })}
      />
      {verdict}
    </Frame>
  )
}

function Frame({ title = 'Preview', badge, children }: { title?: string; badge?: ReactNode; children: ReactNode }) {
  return (
    <section aria-label="Preview" className="flex flex-col gap-2">
      <div className="flex min-h-5 items-center justify-between gap-2">
        <h3 className="font-medium">{title}</h3>
        {badge}
      </div>
      {children}
    </section>
  )
}
