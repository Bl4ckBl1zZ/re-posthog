import { Link } from '@tanstack/react-router'
import { ListFilter } from 'lucide-react'
import type { ReactNode } from 'react'

import { IconButton } from '@/components/button'

import type { AttributeFilter, FilterType } from './api'

/** Attributes by name, each with a button that filters by its value. */
export function AttributeList({
  title,
  values,
  type,
  onFilter,
}: {
  title: string
  values: Record<string, string>
  type: FilterType
  onFilter?: (filter: AttributeFilter) => void
}) {
  const entries = Object.entries(values).sort(([a], [b]) => a.localeCompare(b))
  if (entries.length === 0) return null
  return (
    <section>
      <h3 className="mb-1 font-semibold">{title}</h3>
      <Rows>
        {entries.map(([key, value]) => (
          <Row key={key} name={key}>
            <span className="min-w-0 flex-1">{value === '' ? <span className="text-muted">(empty)</span> : value}</span>
            {onFilter && value !== '' && (
              <IconButton
                label={`Only ${key} = ${value.slice(0, 50)}`}
                icon={<ListFilter size={14} aria-hidden />}
                onClick={() => onFilter({ key, type, operator: 'exact', value: [value] })}
              />
            )}
          </Row>
        ))}
      </Rows>
    </section>
  )
}

export function Rows({ children }: { children: ReactNode }) {
  return <dl className="divide-y divide-line rounded-md border border-line">{children}</dl>
}

export function Row({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] items-center gap-2 px-2 py-1">
      <dt className="text-muted wrap-anywhere">{name}</dt>
      <dd className="flex min-w-0 items-center gap-1 font-mono text-xs wrap-anywhere">{children}</dd>
    </div>
  )
}

const LINK = 'text-accent hover:underline'

/** What else is known about a session or a trace. */
export function SessionLinks({ teamId, session }: { teamId: number; session: string }) {
  return (
    <>
      <span className="min-w-0 flex-1">{session}</span>
      <Link to="/project/$teamId/replay/$sessionId" params={{ teamId, sessionId: session }} className={LINK}>
        Recording
      </Link>
      <Link to="/project/$teamId/logs" params={{ teamId }} search={{ session }} className={LINK}>
        Logs
      </Link>
      <Link to="/project/$teamId/traces" params={{ teamId }} search={{ session }} className={LINK}>
        Traces
      </Link>
    </>
  )
}

export function TraceLink({ teamId, traceId, spanId }: { teamId: number; traceId: string; spanId?: string }) {
  return (
    <Link to="/project/$teamId/traces/$traceId" params={{ teamId, traceId }} search={{ span: spanId }} className={LINK}>
      {traceId}
    </Link>
  )
}
