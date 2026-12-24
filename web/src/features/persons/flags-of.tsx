import { useQuery } from '@tanstack/react-query'
import { Flag } from 'lucide-react'
import { useState } from 'react'

import { type Page, projectPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Input } from '@/components/field'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { AppLink } from '@/components/app-link'
import type { FeatureFlag } from '@/features/flags/api'

import { type FlagReason, reasonsQuery } from './api'

interface Row extends FlagReason {
  key: string
  flag: FeatureFlag | undefined
}
type Kind = 'boolean' | 'multivariate'
type Match = 'match' | 'no'
type Status = 'enabled' | 'disabled'
const ALL = 'all'

const kindOf = ({ flag, value }: Row): Kind => (flag?.filters?.multivariate || typeof value === 'string' ? 'multivariate' : 'boolean')
const matchOf = ({ value }: Row): Match => (value === false ? 'no' : 'match')
const statusOf = ({ flag }: Row): Status => (flag?.active === false ? 'disabled' : 'enabled')
const sentence = (text: string) => (text.charAt(0).toUpperCase() + text.slice(1)).replaceAll('_', ' ')

interface FlagsOfProps {
  label: string
  distinctIds: readonly string[]
  /** Keys by the type of group. */
  groups?: Record<string, string> | undefined
}

/** What somebody, or a group, gets from each flag now, and why. */
export function FlagsOf({ label, distinctIds, groups }: FlagsOfProps) {
  const teamId = useTeamId()
  const [distinctId, setDistinctId] = useState(distinctIds[0] ?? '')
  const [search, setSearch] = useState('')
  const [kind, setKind] = useState<Kind | typeof ALL>(ALL)
  const [match, setMatch] = useState<Match | typeof ALL>(ALL)
  const [status, setStatus] = useState<Status | typeof ALL>(ALL)
  const reasons = useQuery({ ...reasonsQuery(teamId, distinctId, groups), enabled: distinctId !== '' })
  const flags = useQuery({
    queryKey: ['flags', teamId, 'of-people'],
    queryFn: ({ signal }) => request<Page<FeatureFlag>>('GET', projectPath(teamId, 'feature_flags/'), { query: { limit: 500 }, signal }),
    staleTime: 60_000,
  })
  const known = new Map(flags.data?.results.map((flag) => [flag.key, flag]))
  const text = search.trim().toLowerCase()
  const rows = reasons.data
    ? Object.entries(reasons.data)
        .map(([key, reason]): Row => ({ key, ...reason, flag: known.get(key) }))
        .filter((row) => (row.key.toLowerCase().includes(text) || (row.flag?.name ?? '').toLowerCase().includes(text)) && (kind === ALL || kindOf(row) === kind) && (match === ALL || matchOf(row) === match) && (status === ALL || statusOf(row) === status))
    : undefined
  const columns: Column<Row>[] = [
    {
      id: 'key',
      header: 'Key',
      sortValue: ({ key }) => key,
      cell: ({ key, flag }) => (
        <span className="flex min-w-0 flex-col">
          {flag ? (
            <AppLink href={`/project/${teamId}/feature_flags/${flag.id}`} className="font-medium wrap-anywhere hover:text-accent hover:underline">
              {key}
            </AppLink>
          ) : (
            <span className="font-medium wrap-anywhere">{key}</span>
          )}
          {flag?.name && <span className="text-xs text-muted">{flag.name}</span>}
        </span>
      ),
    },
    { id: 'type', header: 'Type', belowOnPhone: true, sortValue: kindOf, cell: (row) => (kindOf(row) === 'boolean' ? 'Boolean' : 'Multivariate') },
    { id: 'value', header: 'Value', sortValue: ({ value }) => String(value), cell: ({ value }) => <Badge {...(value !== false && { tone: 'success' as const })}>{String(value)}</Badge> },
    {
      id: 'match',
      header: 'Match evaluation',
      belowOnPhone: true,
      cell: (row) => (
        <span>
          <span className="font-medium">{matchOf(row) === 'match' ? 'Matched' : 'Not matched'}</span>
          <span className="block text-xs text-muted">{row.evaluation.description ?? sentence(row.evaluation.reason)}</span>
        </span>
      ),
    },
    { id: 'status', header: 'Status', belowOnPhone: true, sortValue: statusOf, cell: (row) => <Badge {...(statusOf(row) === 'enabled' && { tone: 'success' as const })}>{statusOf(row) === 'enabled' ? 'Enabled' : 'Disabled'}</Badge> },
  ]
  return (
    <div className="flex flex-col gap-3">
      {distinctIds.length > 1 && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="font-medium">Choose ID:</span>
          <Select inline aria-label="Distinct ID" options={distinctIds.slice(0, 100).map((id) => ({ value: id, label: id }))} value={distinctId} onChange={setDistinctId} />
          <span className="text-xs text-muted">A flag with a rollout below 100% can differ between the IDs of a person.</span>
        </div>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <div className="mr-auto w-full sm:w-72">
          <Input type="search" aria-label="Search feature flags" placeholder="Search for feature flags" value={search} onValueChange={setSearch} />
        </div>
        <Select
          inline
          aria-label="Type"
          value={kind}
          onChange={setKind}
          options={[
            { value: ALL, label: 'All types' },
            { value: 'boolean', label: 'Boolean' },
            { value: 'multivariate', label: 'Multivariate' },
          ]}
        />
        <Select
          inline
          aria-label="Match evaluation"
          value={match}
          onChange={setMatch}
          options={[
            { value: ALL, label: 'Matched or not' },
            { value: 'match', label: 'Matched' },
            { value: 'no', label: 'Not matched' },
          ]}
        />
        <Select
          inline
          aria-label="Status"
          value={status}
          onChange={setStatus}
          options={[
            { value: ALL, label: 'Any status' },
            { value: 'enabled', label: 'Enabled' },
            { value: 'disabled', label: 'Disabled' },
          ]}
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label={label}
          columns={columns}
          rows={rows}
          rowKey={({ key }) => key}
          defaultSort={{ column: 'key', descending: false }}
          error={reasons.error}
          onRetry={() => void reasons.refetch()}
          empty={<EmptyState icon={<Flag size={20} aria-hidden />} title="No feature flags found" />}
        />
      </div>
    </div>
  )
}
