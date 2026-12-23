import { useQuery } from '@tanstack/react-query'
import { Split } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Field } from '@/components/field'
import { Panel } from '@/components/page'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatDateTime, plural } from '@/lib/format'

import {
  type FlagReason,
  type Person,
  type PersonCohort,
  type PersonGroup,
  personCohortsQuery,
  personFlagsQuery,
  personGroupsQuery,
  personRecordingsQuery,
  type Recording,
  splitPerson,
} from './api'
import { singularOf } from './group-names'

/** To a page of a feature that has its routes in another folder. */
function PageLink({ path, children }: { path: string; children: ReactNode }) {
  const teamId = useTeamId()
  return (
    <a href={`/project/${teamId}/${path}`} className="font-medium text-accent hover:underline">
      {children}
    </a>
  )
}

function duration(seconds: number): string {
  const whole = Math.round(seconds)
  const parts = [Math.floor(whole / 3600), Math.floor(whole / 60) % 60, whole % 60]
  return parts.map((part) => String(part).padStart(2, '0')).join(':')
}

export function PersonRecordings({ person }: { person: Person }) {
  const { team } = useCurrentProject()
  const recordings = useQuery(personRecordingsQuery(team.id, person.uuid))
  const columns: Column<Recording>[] = [
    {
      id: 'start',
      header: `Start (${team.timezone})`,
      cell: ({ id, start_time: start }) => (
        <PageLink path={`replay/${encodeURIComponent(id)}`}>{formatDateTime(start, team.timezone)}</PageLink>
      ),
    },
    {
      id: 'duration',
      header: 'Length',
      align: 'right',
      cell: (row) => duration(row.recording_duration),
      sortValue: (row) => row.recording_duration,
    },
    { id: 'url', header: 'First page', belowOnPhone: true, cell: (row) => <span className="wrap-anywhere">{row.start_url}</span> },
    { id: 'clicks', header: 'Clicks', align: 'right', belowOnPhone: true, cell: (row) => row.click_count, sortValue: (row) => row.click_count },
    {
      id: 'errors',
      header: 'Console errors',
      align: 'right',
      belowOnPhone: true,
      cell: (row) => row.console_error_count,
      sortValue: (row) => row.console_error_count,
    },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={`Recordings of ${person.name}`}
        columns={columns}
        rows={recordings.data?.results}
        rowKey={(row) => row.id}
        error={recordings.error}
        onRetry={() => void recordings.refetch()}
        empty={<EmptyState title="No recordings">Old recordings are deleted by themselves.</EmptyState>}
      />
      {recordings.data?.next != null && (
        <p className="border-t border-line px-4 py-2 text-xs text-muted">These are the last 100. The recordings page has all.</p>
      )}
    </div>
  )
}

const COHORTS: Column<PersonCohort>[] = [
  { id: 'name', header: 'Cohort', cell: ({ id, name }) => <PageLink path={`cohorts/${id}`}>{name}</PageLink>, sortValue: (row) => row.name },
  { id: 'kind', header: 'Kind', cell: (row) => <Badge>{row.is_static ? 'Static' : 'Dynamic'}</Badge> },
]

export function PersonCohorts({ person }: { person: Person }) {
  const cohorts = useQuery(personCohortsQuery(useTeamId(), person.uuid))
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={`Cohorts of ${person.name}`}
        columns={COHORTS}
        rows={cohorts.data?.results}
        rowKey={(row) => row.id}
        error={cohorts.error}
        onRetry={() => void cohorts.refetch()}
        empty={<EmptyState title="In no cohort">Dynamic cohorts are as of their last calculation.</EmptyState>}
      />
    </div>
  )
}

export function PersonGroups({ person }: { person: Person }) {
  const teamId = useTeamId()
  const groups = useQuery(personGroupsQuery(teamId, person.uuid))
  const types = useGroupTypes(teamId)
  const typeOf = (index: number) => {
    const type = types.data?.find((item) => item.group_type_index === index)
    return type ? singularOf(type) : `Type ${index}`
  }
  const columns: Column<PersonGroup>[] = [
    {
      id: 'name',
      header: 'Group',
      cell: ({ group_type_index: index, group_key: key, name }) => (
        <PageLink path={`groups/${index}/${encodeURIComponent(key)}`}>{name}</PageLink>
      ),
      sortValue: (row) => row.name,
    },
    {
      id: 'type',
      header: 'Type',
      cell: (row) => <Badge>{typeOf(row.group_type_index)}</Badge>,
      sortValue: (row) => typeOf(row.group_type_index),
    },
    {
      id: 'seen',
      header: 'Last event',
      belowOnPhone: true,
      cell: (row) => <TimeAgo value={row.last_seen} />,
      sortValue: (row) => row.last_seen,
    },
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        label={`Groups of ${person.name}`}
        columns={columns}
        rows={groups.data?.results}
        rowKey={(row) => `${row.group_type_index} ${row.group_key}`}
        error={groups.error}
        onRetry={() => void groups.refetch()}
        empty={<EmptyState title="In no group">No event of the last 90 days has a group.</EmptyState>}
      />
    </div>
  )
}

const FLAGS: Column<[string, FlagReason]>[] = [
  { id: 'key', header: 'Flag', cell: ([key]) => <span className="font-medium wrap-anywhere">{key}</span>, sortValue: ([key]) => key },
  {
    id: 'value',
    header: 'Value',
    cell: ([, { value }]) => (
      <Badge {...(value !== false && { tone: 'success' as const })}>
        {value === true ? 'On' : value === false ? 'Off' : value}
      </Badge>
    ),
    sortValue: ([, { value }]) => String(value),
  },
  {
    id: 'reason',
    header: 'Why',
    belowOnPhone: true,
    cell: ([, { evaluation }]) => evaluation.description ?? evaluation.reason,
  },
]

export function PersonFlags({ person }: { person: Person }) {
  const [distinctId, setDistinctId] = useState(person.distinct_ids[0] ?? '')
  const flags = useQuery({ ...personFlagsQuery(useTeamId(), distinctId), enabled: distinctId !== '' })
  return (
    <Panel
      flush
      title="What this person gets now"
      description="A flag with a rollout below 100% can differ between the distinct IDs of a person."
      actions={
        person.distinct_ids.length > 1 && (
          <div className="w-64">
            <Field label="Distinct ID" hideLabel>
              <Select
                options={person.distinct_ids.slice(0, 100).map((id) => ({ value: id, label: id }))}
                value={distinctId}
                onChange={setDistinctId}
              />
            </Field>
          </div>
        )
      }
    >
      <DataTable
        label={`Feature flags of ${person.name}`}
        columns={FLAGS}
        rows={flags.data && Object.entries(flags.data)}
        rowKey={([key]) => key}
        defaultSort={{ column: 'key', descending: false }}
        error={flags.error}
        onRetry={() => void flags.refetch()}
        empty={<EmptyState title="No feature flags">This project has no active flags.</EmptyState>}
      />
    </Panel>
  )
}

export function PersonIds({ person, onSplit }: { person: Person; onSplit: () => Promise<unknown> }) {
  const teamId = useTeamId()
  const ids = person.distinct_ids
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [asking, setAsking] = useState(false)
  const split = useMutation({
    mutationFn: (split: string[]) => splitPerson(teamId, person.uuid, split),
    onSuccess: async (_, split) => {
      toast.success(`Split off ${plural(split.length, 'ID')}`, 'The events move within a few seconds.')
      setAsking(false)
      setChosen(new Set())
      await onSplit()
    },
  })
  const toggle = (id: string, on: boolean) => {
    const next = new Set(chosen)
    if (on) next.add(id)
    else next.delete(id)
    setChosen(next)
  }
  const columns: Column<string>[] = [
    {
      id: 'id',
      header: 'Distinct ID',
      cell: (id) =>
        ids.length > 1 ? (
          <Checkbox
            label={<span className="font-mono text-xs font-normal wrap-anywhere">{id}</span>}
            checked={chosen.has(id)}
            onChange={(on) => toggle(id, on)}
          />
        ) : (
          <span className="font-mono text-xs wrap-anywhere">{id}</span>
        ),
    },
    { id: 'copy', header: 'Copy', hideHeader: true, align: 'right', width: '4rem', cell: (id) => <CopyButton text={id} label="Copy ID" /> },
  ]
  const isAll = chosen.size === ids.length
  return (
    <Panel
      flush
      title="Distinct IDs"
      description="Every ID under which your app sent events of this person."
      actions={
        ids.length > 1 && (
          <Button icon={<Split size={14} aria-hidden />} disabled={chosen.size === 0 || isAll} onClick={() => setAsking(true)}>
            {isAll ? 'One ID must stay' : 'Split off'}
          </Button>
        )
      }
    >
      <DataTable
        label={`Distinct IDs of ${person.name}`}
        columns={columns}
        rows={ids}
        rowKey={(id) => id}
        {...(ids.length > 200 && { height: '32rem' })}
      />
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={`Split off ${plural(chosen.size, 'ID')}?`}
        confirmLabel="Split off"
        onConfirm={() => split.mutate([...chosen])}
        pending={split.isPending}
        error={split.error}
      >
        Each of them becomes a person of its own with its events, and without properties. The properties stay with{' '}
        {person.name}.
      </ConfirmDialog>
    </Panel>
  )
}
