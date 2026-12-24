import { useQuery } from '@tanstack/react-query'
import { useId } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import type { Tone } from '@/components/banner'
import { Button } from '@/components/button'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { formatNumber, plural } from '@/lib/format'

import { type AttributeFilter, type LogsFilter, type Pattern, patternsQuery } from './api'
import { formatLogTime } from './format'
import { LevelBadge } from './level-badge'
import type { LogsSearch } from './search'
import { earlier } from './time-range'

const BASELINES = [
  { value: 'previous', label: 'vs. preceding period' },
  { value: 'week', label: 'vs. same time last week' },
] as const
type Baseline = NonNullable<LogsSearch['compare']>

export function PatternCompare({ compare, onChange }: { compare: Baseline | undefined; onChange: (compare: Baseline | undefined) => void }) {
  return (
    <span className="flex items-center gap-2">
      <Switch label="Compare" checked={compare !== undefined} onChange={(on) => onChange(on ? 'previous' : undefined)} />
      {compare !== undefined && <Select inline aria-label="Compare with" options={BASELINES} value={compare} onChange={onChange} />}
    </span>
  )
}

const LEVEL_ORDER = ['fatal', 'error', 'warn', 'info', 'debug', 'trace']
/** The worst level among its examples. */
const levelOf = ({ examples }: Pattern) => LEVEL_ORDER.find((level) => examples.some(({ severity_text }) => severity_text === level)) ?? ''

/** What stands for changing parts has another colour. */
function Text({ pattern }: { pattern: string }) {
  return pattern.split(/(<[a-z_]+>)/).map((part, index) =>
    index % 2 === 1 ? (
      <span key={index} className="rounded-sm bg-accent-soft px-0.5 text-accent">
        {part}
      </span>
    ) : (
      part
    ),
  )
}

/** Its counts over the time, as small bars. */
function Trend({ values }: { values: number[] }) {
  const title = useId()
  const most = Math.max(1, ...values)
  return (
    <svg role="img" aria-labelledby={title} viewBox={`0 0 ${values.length * 4} 20`} className="h-5 w-24 text-accent" preserveAspectRatio="none">
      <title id={title}>{`Over the time: ${values.map((value) => Math.round(value)).join(', ')}`}</title>
      {values.map((value, index) => {
        const height = value === 0 ? 0 : Math.max(1, (value / most) * 20)
        return <rect key={index} x={index * 4} y={20 - height} width={3} height={height} fill="currentColor" />
      })}
    </svg>
  )
}

export type Change = { kind: 'new' | 'gone' | 'up' | 'down' | 'same'; label: string; size: number }

/** Now against the other time, which is as long. */
export function changeOf(now: number, before: number): Change {
  if (before === 0) return { kind: 'new', label: 'New', size: Infinity }
  if (now === 0) return { kind: 'gone', label: 'Gone', size: Infinity }
  const factor = now >= before ? now / before : before / now
  if (factor < 1.1) return { kind: 'same', label: 'Same', size: 1 }
  const kind = now >= before ? 'up' : 'down'
  return { kind, label: `×${factor < 10 ? factor.toFixed(1) : factor.toFixed(0)} ${kind === 'up' ? '↑' : '↓'}`, size: factor }
}
const TONES: Record<Change['kind'], Tone | undefined> = { new: 'info', gone: undefined, up: 'warning', down: 'success', same: undefined }

const changeOfPattern = (one: Pattern) => changeOf(one.estimated_count, one.baseline_count ?? 0)

/** Logs that say the same with other numbers, ids and times in them. */
export function Patterns({
  filter,
  compare,
  timeZone,
  onPick,
}: {
  filter: LogsFilter
  compare: Baseline | undefined
  timeZone: string
  onPick: (filter: AttributeFilter) => void
}) {
  const teamId = useTeamId()
  // By the minute, or each drawing would ask for another time.
  const minute = Math.floor(Date.now() / 60_000) * 60_000
  const other = compare === undefined ? null : earlier(filter.dateRange, compare, minute)
  const found = useQuery(patternsQuery(teamId, filter, other))
  const data = found.data
  const about = (value: number) => `${data?.sampled ? '~' : ''}${formatNumber(Math.round(value))}`
  const level: Column<Pattern> = { id: 'level', header: 'Level', width: '5rem', belowOnPhone: true, cell: (one) => <LevelBadge level={levelOf(one) || 'info'} /> }
  const pattern: Column<Pattern> = {
    id: 'pattern',
    header: 'Pattern',
    cell: (one) => (
      <span className="line-clamp-3 min-w-56 font-mono text-xs wrap-anywhere max-sm:min-w-0">
        <Text pattern={one.pattern} />
      </span>
    ),
  }
  const services: Column<Pattern> = { id: 'services', header: 'Services', width: '10rem', belowOnPhone: true, cell: (one) => one.services.join(', ') }
  const columns: Column<Pattern>[] =
    compare === undefined
      ? [
          level,
          pattern,
          { id: 'trend', header: 'Trend', width: '7rem', belowOnPhone: true, cell: (one) => <Trend values={one.trend} /> },
          { id: 'count', header: 'Count', align: 'right', width: '6rem', sortValue: (one) => one.estimated_count, cell: (one) => about(one.estimated_count) },
          {
            id: 'share',
            header: 'Share',
            align: 'right',
            width: '5rem',
            belowOnPhone: true,
            sortValue: (one) => one.volume_share_pct,
            cell: (one) => `${one.volume_share_pct.toFixed(1)}%`,
          },
          {
            id: 'errors',
            header: 'Errors',
            align: 'right',
            width: '6rem',
            belowOnPhone: true,
            sortValue: (one) => one.estimated_error_count,
            cell: (one) => <span className={one.estimated_error_count > 0 ? 'text-danger' : 'text-muted'}>{about(one.estimated_error_count)}</span>,
          },
          services,
          {
            id: 'last',
            header: 'Last seen',
            width: '12.5rem',
            belowOnPhone: true,
            sortValue: (one) => one.last_seen,
            cell: (one) => formatLogTime(one.last_seen, timeZone),
          },
        ]
      : [
          {
            id: 'change',
            header: 'Change',
            width: '6rem',
            sortValue: (one) => changeOfPattern(one).size,
            cell: (one) => {
              const { kind, label } = changeOfPattern(one)
              const tone = TONES[kind]
              return <Badge {...(tone && { tone })}>{label}</Badge>
            },
          },
          level,
          pattern,
          { id: 'now', header: 'Now', align: 'right', width: '6rem', sortValue: (one) => one.estimated_count, cell: (one) => about(one.estimated_count) },
          {
            id: 'baseline',
            header: 'Baseline',
            align: 'right',
            width: '6rem',
            sortValue: (one) => one.baseline_count,
            cell: (one) => about(one.baseline_count ?? 0),
          },
          services,
        ]
  const changes = data?.patterns.filter((one) => changeOfPattern(one).kind !== 'same').length ?? 0
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      {data && (
        <p role="status" className="px-3 py-2 text-xs text-muted">
          {compare === undefined ? plural(data.patterns.length, 'pattern') : plural(changes, 'change')}
          {data.sampled && ` · from ${formatNumber(data.scanned_count)} of ${formatNumber(data.total_count)} logs, so the numbers are estimates`}
        </p>
      )}
      <DataTable
        // The order at the start depends on what is shown.
        key={compare ?? 'one'}
        label="Patterns"
        columns={columns}
        rows={data?.patterns}
        rowKey={(one) => one.pattern}
        defaultSort={{ column: compare === undefined ? 'count' : 'change', descending: true }}
        expand={(one) => <Details pattern={one} timeZone={timeZone} onPick={onPick} />}
        error={found.error}
        onRetry={() => void found.refetch()}
        empty={<EmptyState title="No patterns found">Choose a longer time or fewer filters.</EmptyState>}
      />
    </div>
  )
}

function Details({ pattern: one, timeZone, onPick }: { pattern: Pattern; timeZone: string; onPick: (filter: AttributeFilter) => void }) {
  const regex = one.match_regex
  return (
    <div className="flex flex-col gap-2 px-4 py-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs">
        {regex !== null && (
          <Button size="sm" onClick={() => onPick({ key: 'message', type: 'log', operator: 'regex', value: [regex] })}>
            View matching logs
          </Button>
        )}
        <span>
          <span className="text-muted">First seen</span> {formatLogTime(one.first_seen, timeZone)}
        </span>
        <span>
          <span className="text-muted">Last seen</span> {formatLogTime(one.last_seen, timeZone)}
        </span>
      </div>
      <p className="font-mono text-xs wrap-anywhere">
        <Text pattern={one.pattern} />
      </p>
      <h3 className="text-xs font-semibold text-muted uppercase">Examples</h3>
      <ul className="flex flex-col gap-1 font-mono text-xs">
        {one.examples.map((example, index) => (
          <li key={index} className="flex gap-2">
            <span className="shrink-0 text-muted tabular-nums">{formatLogTime(example.timestamp, timeZone)}</span>
            <span className="min-w-0 wrap-anywhere">{example.body}</span>
          </li>
        ))}
      </ul>
    </div>
  )
}
