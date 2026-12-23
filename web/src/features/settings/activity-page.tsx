import { useInfiniteQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { PageHeader } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { displayName, type Organization } from '@/features/auth/api'

import { type Activity, activityQuery } from './api'

/** What the server calls a thing, and what people call it. */
const KINDS: Record<string, string> = {
  Organization: 'organisation',
  OrganizationMembership: 'member',
  OrganizationInvite: 'invite',
  Project: 'project',
  Team: 'project settings',
  User: 'account',
  PersonalAPIKey: 'personal API key',
  ProjectSecretAPIKey: 'server key',
  FeatureFlag: 'feature flag',
  AlertConfiguration: 'alert',
  BatchExport: 'batch export',
  HogFunction: 'destination',
  SessionRecordingPlaylist: 'playlist',
  ErrorTrackingIssue: 'error',
  ErrorTrackingRule: 'error rule',
  ErrorTrackingSymbolSet: 'source map',
}

const words = (name: string) => name.replaceAll('_', ' ').replaceAll(/([a-z])([A-Z])/g, '$1 $2').toLowerCase()
const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

/** Such as `Project settings updated: timezone, app urls` or `Insight “Sign-ups” created`. */
export function describeActivity({ scope, activity, detail }: Pick<Activity, 'scope' | 'activity' | 'detail'>): string {
  const name = typeof detail.name === 'string' && detail.name !== '' ? ` “${detail.name}”` : ''
  const what = sentence(`${KINDS[scope] ?? words(scope)}${name} ${words(activity)}`)
  const fields = Array.isArray(detail.fields) ? detail.fields.map(String).map(words) : []
  return fields.length > 0 ? `${what}: ${fields.join(', ')}` : what
}

const columnsFor = (organization: Organization): Column<Activity>[] => [
  { id: 'what', header: 'What', cell: (entry) => <span className="wrap-anywhere">{describeActivity(entry)}</span> },
  {
    id: 'who',
    header: 'Who',
    belowOnPhone: true,
    cell: ({ user }) => (user ? displayName(user) : <span className="text-muted">Former member or the server</span>),
  },
  {
    id: 'where',
    header: 'Where',
    belowOnPhone: true,
    cell: ({ team_id, scope, item_id }) => {
      const project = scope === 'Project' ? Number(item_id) : organization.teams.find(({ id }) => id === team_id)?.project_id
      return organization.projects.find(({ id }) => id === project)?.name ?? <span className="text-muted">–</span>
    },
  },
  { id: 'when', header: 'When', cell: ({ created_at }) => <TimeAgo value={created_at} /> },
]

export function ActivityPage() {
  const { organization, isAdmin } = useCurrentProject()
  const [scope, setScope] = useState('')
  const list = useInfiniteQuery({ ...activityQuery(organization.id, scope || null), enabled: isAdmin })
  return (
    <>
      <PageHeader
        title="Activity"
        description={`Who changed what in ${organization.name}. Entries are kept for a year.`}
        actions={
          isAdmin && (
            <Select
              aria-label="Kind of change"
              options={[
                { value: '', label: 'All changes' },
                ...Object.entries(KINDS).map(([value, label]) => ({ value, label: sentence(label) })),
              ]}
              value={scope}
              onChange={setScope}
            />
          )
        }
      />
      {isAdmin ? (
        <DataTable
          label="Activity"
          columns={columnsFor(organization)}
          rows={list.data?.pages.flat()}
          rowKey={({ id }) => id}
          error={list.isFetchNextPageError ? null : list.error}
          onRetry={() => void list.refetch()}
          empty={<EmptyState title="Nothing yet">Changes to projects, people and keys show up here.</EmptyState>}
          more={{
            hasMore: list.hasNextPage,
            isLoading: list.isFetchingNextPage,
            error: list.isFetchNextPageError ? list.error : null,
            load: () => void list.fetchNextPage(),
          }}
        />
      ) : (
        <Banner>Only administrators can see this.</Banner>
      )}
    </>
  )
}
