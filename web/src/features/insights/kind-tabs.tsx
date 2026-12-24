import { useState } from 'react'

import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'

import { type InsightKind, type InsightQuery, KINDS, switchKind } from './query'

const TAB = '-mb-px h-10 shrink-0 border-b-2 font-medium outline-offset-[-2px]'
const CLOSED = 'border-transparent text-muted hover:text-text'

interface KindTabsProps {
  query: InsightQuery
  onChange: (query: InsightQuery) => void
  /** SQL has an editor of its own. */
  onSql: () => void
}

/** The kinds of insight. What the next one cannot use comes back with the one that had it. */
export function KindTabs({ query, onChange, onSql }: KindTabsProps) {
  const [left, setLeft] = useState<Partial<Record<InsightKind, InsightQuery>>>({})
  const go = (kind: InsightKind) => {
    if (kind === query.kind) return
    setLeft({ ...left, [query.kind]: query })
    onChange(switchKind(query, kind, left[kind]))
  }
  return (
    <div role="group" aria-label="Kind of insight" className="flex max-w-full gap-4 overflow-x-auto border-b border-line md:gap-8">
      {KINDS.map(({ kind, label, hint }) => (
        <Tooltip key={kind} content={hint}>
          <button type="button" aria-pressed={kind === query.kind} onClick={() => go(kind)} className={cx(TAB, kind === query.kind ? 'border-accent text-accent' : CLOSED)}>
            {label}
          </button>
        </Tooltip>
      ))}
      <Tooltip content="Opens the SQL editor with this insight as a query.">
        <button type="button" onClick={onSql} className={cx(TAB, CLOSED)}>
          SQL
        </button>
      </Tooltip>
    </div>
  )
}
