import { type LinkProps, Link } from '@tanstack/react-router'
import { ChartLine, FlaskConical, type LucideIcon, MessageSquareText, MousePointerClick, Send, Users } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Input } from '@/components/field'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'

import { authorName, type Reference } from './api'
import { TableBox } from './section'

const KINDS: Record<Reference['type'], { label: string; icon: LucideIcon }> = {
  insight: { label: 'Insight', icon: ChartLine },
  experiment: { label: 'Experiment', icon: FlaskConical },
  action: { label: 'Action', icon: MousePointerClick },
  cohort: { label: 'Cohort', icon: Users },
  destination: { label: 'Destination', icon: Send },
  survey: { label: 'Survey', icon: MessageSquareText },
}

export const kindOfReference = (type: Reference['type']) => KINDS[type].label

/** Its page. What belongs to one environment is found there, whichever is open. */
export function linkTo(reference: Reference, current: number): LinkProps {
  const { type, id, short_id: shortId } = reference
  const teamId = reference.team_id ?? current
  const path = `/project/${teamId}/`
  const page = {
    insight: `insights/${shortId ?? id}`,
    experiment: `experiments/${id}`,
    action: `actions/${id}`,
    cohort: `cohorts/${id}`,
    destination: `destinations/${id}`,
    survey: `surveys/${id}`,
  }[type]
  return { to: path + page } as unknown as LinkProps
}

export function ReferenceLink({ reference }: { reference: Reference }) {
  const teamId = useTeamId()
  return (
    <Link {...linkTo(reference, teamId)} className="rounded-sm font-medium wrap-anywhere hover:underline">
      {reference.name || <i>Untitled {KINDS[reference.type].label.toLowerCase()}</i>}
    </Link>
  )
}

interface ReferencesTableProps {
  label: string
  references: readonly Reference[] | undefined
  error: Error | null
  onRetry: () => void
  empty: string
  /** Of one kind only, there is nothing to tell apart. */
  hideType?: boolean
}

/** What uses an event or an action, with a search over it. */
export function ReferencesTable({ label, references, error, onRetry, empty, hideType = false }: ReferencesTableProps) {
  const [search, setSearch] = useState('')
  const text = search.trim().toLowerCase()
  const rows = references?.filter((one) => `${one.name} ${KINDS[one.type].label}`.toLowerCase().includes(text))
  const columns: Column<Reference>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (row) => {
        const { icon: Icon } = KINDS[row.type]
        return (
          <span className="flex min-w-0 items-center gap-2">
            <Icon size={16} className="shrink-0 text-muted" aria-hidden />
            <ReferenceLink reference={row} />
          </span>
        )
      },
      sortValue: (row) => row.name,
    },
    ...(hideType
      ? []
      : [{ id: 'type', header: 'Type', belowOnPhone: true, cell: (row: Reference) => KINDS[row.type].label, sortValue: (row: Reference) => KINDS[row.type].label }]),
    { id: 'author', header: 'Created by', belowOnPhone: true, cell: (row) => <Author of={row.created_by} />, sortValue: (row) => authorName(row.created_by) },
    { id: 'created', header: 'Created', align: 'right', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} />, sortValue: (row) => row.created_at },
  ]
  return (
    <>
      <div className="w-full sm:w-72">
        <Input type="search" aria-label={`Search: ${label}`} placeholder="Search…" value={search} onValueChange={setSearch} />
      </div>
      <TableBox>
        <DataTable
          label={label}
          columns={columns}
          rows={rows}
          rowKey={(row) => `${row.type} ${row.id}`}
          defaultSort={{ column: 'created', descending: true }}
          error={error}
          onRetry={onRetry}
          empty={<EmptyState title={text === '' ? empty : 'Nothing found'} />}
        />
      </TableBox>
    </>
  )
}
