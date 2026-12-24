import { useQuery } from '@tanstack/react-query'
import { BarChart3, Check, Columns3, SquareMinus, SquarePlus } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { PersonName } from '@/features/persons/person-card'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { cx } from '@/lib/cx'
import type { DateRange } from '@/lib/date-range'
import { formatNumber } from '@/lib/format'

import { type AttributeFilter, attributeValuesQuery, type FilterType, type Product, settingsQuery } from './api'
import { isPersonKey, isSessionKey } from './format'

export interface AttributeActions {
  product: Product
  /** Where its values are counted. */
  dateRange: DateRange
  onFilter: (filter: AttributeFilter) => void
  /** Whether an attribute has a column, and the button that changes it. */
  hasColumn: (type: FilterType, key: string) => boolean
  onColumn: (type: FilterType, key: string) => void
}

/** Attributes by name. Each can become a filter or a column, and shows how often its values are there. */
export function AttributeList({
  title,
  values,
  type,
  at,
  actions,
  empty,
}: {
  title: string
  values: Record<string, string>
  type: FilterType
  /** Time of the log or span, where its recording begins to play. */
  at?: string
  actions?: AttributeActions | undefined
  /** What it says without any. Nothing is shown if this is missing. */
  empty?: string
}) {
  const [open, setOpen] = useState<string | null>(null)
  const entries = Object.entries(values).sort(([a], [b]) => a.localeCompare(b))
  if (entries.length === 0 && empty === undefined) return null
  return (
    <section>
      <h3 className="mb-1 text-xs font-semibold text-muted uppercase">{title}</h3>
      {entries.length === 0 ? (
        <p className="text-xs text-muted">{empty}</p>
      ) : (
        <Rows>
          {entries.map(([key, value]) => (
            <Row
              key={key}
              name={key}
              copy={value}
              buttons={
                actions && (
                  <Buttons
                    filter={{ key, type, value }}
                    actions={actions}
                    isOpen={open === key}
                    onToggle={() => setOpen(open === key ? null : key)}
                  />
                )
              }
              below={open === key && actions && <Breakdown filter={{ key, type, value }} actions={actions} />}
            >
              <AttributeValue name={key} value={value} at={at} />
            </Row>
          ))}
        </Rows>
      )}
    </section>
  )
}

interface One {
  key: string
  type: FilterType
  value: string
}

function Buttons({ filter: { key, type, value }, actions, isOpen, onToggle }: { filter: One; actions: AttributeActions; isOpen: boolean; onToggle: () => void }) {
  const [applied, setApplied] = useState<'exact' | 'is_not' | null>(null)
  useEffect(() => {
    if (applied === null) return
    const timer = setTimeout(() => setApplied(null), 1500)
    return () => clearTimeout(timer)
  }, [applied])
  const add = (operator: 'exact' | 'is_not') => {
    // The empty text is no value that a filter can have.
    actions.onFilter(value === '' ? { key, type, operator: operator === 'exact' ? 'is_not_set' : 'is_set' } : { key, type, operator, value: [value] })
    setApplied(operator)
  }
  const done = <Check size={14} className="text-success" aria-hidden />
  const isColumn = actions.hasColumn(type, key)
  return (
    <span className="flex shrink-0">
      <IconButton
        size="sm"
        label={`Add ${key} as filter`}
        icon={applied === 'exact' ? done : <SquarePlus size={14} aria-hidden />}
        onClick={() => add('exact')}
      />
      <IconButton
        size="sm"
        label={`Exclude ${key} as filter`}
        icon={applied === 'is_not' ? done : <SquareMinus size={14} aria-hidden />}
        onClick={() => add('is_not')}
      />
      <IconButton
        size="sm"
        label={`Show breakdown of ${key}`}
        aria-expanded={isOpen}
        icon={<BarChart3 size={14} aria-hidden />}
        onClick={onToggle}
      />
      <IconButton
        size="sm"
        label={isColumn ? `Remove ${key} from columns` : `Add ${key} as column`}
        aria-pressed={isColumn}
        icon={<Columns3 size={14} className={cx(isColumn && 'text-success')} aria-hidden />}
        onClick={() => actions.onColumn(type, key)}
      />
    </span>
  )
}

/** How often the most frequent values of an attribute are there. */
function Breakdown({ filter: { key, type, value }, actions }: { filter: One; actions: AttributeActions }) {
  const kind = type.includes('resource') ? 'resource' : 'log'
  const found = useQuery(attributeValuesQuery(useTeamId(), actions.product, kind, actions.dateRange, key, ''))
  const all = found.data?.results ?? []
  const total = all.reduce((sum, { count }) => sum + count, 0)
  if (found.error) return <p className="px-2 pb-2 text-xs text-danger">{found.error.message}</p>
  if (found.isPending) return <p className="px-2 pb-2 text-xs text-muted">Loading…</p>
  if (all.length === 0) return <p className="px-2 pb-2 text-xs text-muted">Its values are too long to count, or not counted yet.</p>
  return (
    <ul aria-label={`Values of ${key}`} className="flex flex-col gap-0.5 px-2 pb-2">
      {all.slice(0, 10).map(({ name, count }) => (
        <li key={name}>
          <button
            type="button"
            title={`Only ${key} = ${name}`}
            onClick={() => actions.onFilter({ key, type, operator: 'exact', value: [name] })}
            className={cx('relative flex w-full items-center gap-2 rounded-sm px-1.5 py-0.5 text-left text-xs hover:bg-sunken', name === value && 'font-medium')}
          >
            <span aria-hidden className="absolute inset-y-0 left-0 rounded-sm bg-accent-soft" style={{ width: `${(count / total) * 100}%` }} />
            <span className="relative min-w-0 flex-1 truncate font-mono">{name}</span>
            <span className="relative text-muted tabular-nums">
              {formatNumber(count)} · {((count / total) * 100).toFixed(1)}%
            </span>
          </button>
        </li>
      ))}
    </ul>
  )
}

/** A person opens a card, and a session its recording. */
function AttributeValue({ name, value, at }: { name: string; value: string; at?: string | undefined }) {
  const settings = useQuery(settingsQuery(useTeamId())).data
  if (value === '') return <span className="text-muted italic">(empty)</span>
  if (isPersonKey(name, settings?.distinct_id_attribute_keys)) return <PersonName person={{ distinctId: value }} />
  if (isSessionKey(name, settings?.session_id_attribute_keys)) {
    return (
      <>
        <span>{value}</span> <RecordingButton sessionId={value} {...(at !== undefined && { at })} label="Recording" />
      </>
    )
  }
  return value
}

export function Rows({ children }: { children: ReactNode }) {
  return <ul className="divide-y divide-line rounded-md border border-line">{children}</ul>
}

export function Row({
  name,
  children,
  buttons,
  copy,
  below,
}: {
  name: string
  children: ReactNode
  buttons?: ReactNode
  /** Adds a button that copies this. */
  copy?: string
  below?: ReactNode
}) {
  return (
    // Names and values with buttons around them, which a list of definitions may not hold.
    <li>
      <div className="flex items-start gap-1 px-1 py-0.5">
        {buttons}
        <span className="w-2/5 shrink-0 px-1 py-1 font-mono text-xs text-muted wrap-anywhere">{name}</span>
        <span className="min-w-0 flex-1 py-1 font-mono text-xs wrap-anywhere">{children}</span>
        {copy !== undefined && copy !== '' && (
          <span className="shrink-0">
            <CopyButton text={copy} label={`Copy ${name}`} />
          </span>
        )}
      </div>
      {below}
    </li>
  )
}
