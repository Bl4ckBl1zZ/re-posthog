import { Info } from 'lucide-react'
import type { ReactNode } from 'react'

import { IconButton } from '@/components/button'
import { Popover } from '@/components/popover'
import { describeFilter, type PropertyFilter } from '@/components/property-filter'
import { breakdownsOf, cohortsOf } from '@/components/series/breakdown'
import { seriesLetter, seriesName, type SeriesNode } from '@/components/series/series'
import { EditInPlace } from '@/components/scene'
import { TimeAgo } from '@/components/time'
import { type InsightQuery, isInsightQuery, sourceOf } from '@/features/insights/query'
import { describeDateRange } from '@/lib/date-range'

import type { DashboardFilters, TileInsight } from './api'
import { insightName, kindOf } from './names'
import { Freshness } from './tile'

/** The conditions of a list or of groups, one after the other. */
export function conditionsOf(properties: unknown): PropertyFilter[] {
  if (Array.isArray(properties)) return properties.flatMap((item) => (isGroup(item) ? conditionsOf(item) : [item as PropertyFilter]))
  return isGroup(properties) ? conditionsOf(properties.values) : []
}
const isGroup = (value: unknown): value is { values: unknown[] } => typeof value === 'object' && value !== null && 'values' in value && Array.isArray(value.values)

interface InsightInfoProps {
  insight: TileInsight
  /** What the tile was calculated with, on top of the insight. */
  filters: DashboardFilters | undefined
  computedAt?: string | null
  /** Without it, the texts are only shown. */
  onChange?: ((change: { name?: string; description?: string }) => Promise<unknown>) | undefined
}

/** What an insight measures, with which filters, and who made it. */
export function InsightInfo({ insight, filters, computedAt = null, onChange }: InsightInfoProps) {
  const name = insightName(insight)
  const source = sourceOf(insight.query)
  const query: InsightQuery | null = isInsightQuery(source) ? source : null
  const range = filters?.date_from || filters?.date_to ? filters : (source.dateRange as DashboardFilters | null | undefined)
  const conditions = [...conditionsOf(source.properties), ...conditionsOf(filters?.properties)]
  const breakdown = filters?.breakdown_filter ?? query?.breakdownFilter ?? {}
  const by = [...breakdownsOf(breakdown).map(({ property }) => property), ...(cohortsOf(breakdown).length > 0 ? ['cohorts'] : [])]
  const { created_by: maker, created_at: madeAt, last_modified_by: editor, last_modified_at: changedAt } = insight
  const who = (person: { first_name?: string; email?: string } | null | undefined) => person?.first_name || person?.email
  return (
    <Popover label={`About ${name}`} trigger={<IconButton size="sm" label={`About ${name}`} icon={<Info size={14} aria-hidden />} />}>
      <div className="flex w-[min(24rem,calc(100vw-2rem))] flex-col gap-3 p-3">
        <div className="flex flex-col gap-0.5">
          <p className="flex items-center gap-1 text-xs text-muted">
            {kindOf(insight.query)} · {range?.date_from || range?.date_to ? describeDateRange({ date_from: range.date_from ?? null, date_to: range.date_to ?? null }) : 'Last 7 days'}
            {computedAt !== null && <Freshness at={computedAt} />}
          </p>
          {onChange ? (
            <>
              <div className="font-semibold">
                <EditInPlace key={name} label="insight name" value={name} placeholder="Name" onSave={(next) => onChange({ name: next })} />
              </div>
              <EditInPlace key={insight.description} label="insight description" value={insight.description} placeholder="Add a description" onSave={(next) => onChange({ description: next })} />
            </>
          ) : (
            <>
              <p className="font-semibold">{name}</p>
              {insight.description && <p className="text-muted">{insight.description}</p>}
            </>
          )}
        </div>
        {query?.series && query.series.length > 0 && (
          <Part title={query.kind === 'FunnelsQuery' ? 'Steps' : 'Series'}>
            {query.series.map((node: SeriesNode, index) => (
              <li key={index} className="flex gap-2">
                <span className="w-5 shrink-0 text-center font-medium text-muted">{query.kind === 'FunnelsQuery' ? index + 1 : seriesLetter(index)}</span>
                <span className="min-w-0 wrap-anywhere">
                  {seriesName(node)}
                  {typeof node.math === 'string' && node.math !== 'total' && <span className="text-muted"> · {node.math.replaceAll('_', ' ')}</span>}
                </span>
              </li>
            ))}
          </Part>
        )}
        <Part title="Filters">
          {conditions.length === 0 ? <li className="text-muted">None</li> : conditions.map((condition, index) => <li key={index} className="wrap-anywhere">{describeFilter(condition)}</li>)}
          {(filters?.filterTestAccounts ?? source.filterTestAccounts) === true && <li>Without internal and test users</li>}
        </Part>
        {by.length > 0 && (
          <Part title="Breakdown">
            <li className="wrap-anywhere">{by.join(', ')}</li>
          </Part>
        )}
        <div className="border-t border-line pt-2 text-xs text-muted">
          {madeAt && (
            <p>
              Created {who(maker) && `by ${who(maker)} `}
              <TimeAgo value={madeAt} />
            </p>
          )}
          {changedAt && (
            <p>
              Changed {who(editor) && `by ${who(editor)} `}
              <TimeAgo value={changedAt} />
            </p>
          )}
        </div>
      </div>
    </Popover>
  )
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section>
      <h3 className="mb-1 text-xs font-medium text-muted">{title}</h3>
      <ul className="flex flex-col gap-1">{children}</ul>
    </section>
  )
}
