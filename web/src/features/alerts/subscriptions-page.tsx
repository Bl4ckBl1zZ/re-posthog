import { getRouteApi, Link } from '@tanstack/react-router'
import { ChartLine, Ellipsis, LayoutDashboard, Mail, Pencil, Plus, Send, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { usePages } from '@/api/pages'
import { useMe, useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useListMemory } from '@/lib/list-memory'
import { useSearchText } from '@/lib/search-text'

import { channelLabel, CHANNELS, type Subscription, subscriptionsKey, subscriptionsPath } from './api'
import { CreatedBy, ListFilters } from './created-by'
import { DestinationCell } from './destination-cell'
import { capital } from './recurrence'
import type { SubscriptionsSearch } from './routes'
import { subscriptionName, useSubscriptionActions } from './subscription-actions'
import { SubscriptionDialog } from './subscription-form'

const route = getRouteApi('/signed-in/project/$teamId/subscriptions')

const TABS = [
  { value: 'all', label: 'All subscriptions' },
  { value: 'mine', label: 'My subscriptions' },
  { value: 'dashboard', label: 'Dashboard' },
  { value: 'insight', label: 'Insight' },
] as const

const ANY = 'any'

/** The insight or dashboard that is sent. */
export function ResourceLink({ subscription: { insight_short_id, dashboard, resource_name } }: { subscription: Subscription }) {
  const teamId = useTeamId()
  const className = 'rounded-sm font-medium wrap-anywhere hover:underline'
  if (insight_short_id) {
    return (
      <Link to="/project/$teamId/insights/$shortId" params={{ teamId, shortId: insight_short_id }} className={className}>
        {resource_name ?? 'Insight'}
      </Link>
    )
  }
  if (dashboard !== null) {
    return (
      <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: dashboard }} className={className}>
        {resource_name ?? 'Dashboard'}
      </Link>
    )
  }
  return <span className="text-muted">–</span>
}

export function SubscriptionsPage() {
  const teamId = useTeamId()
  const me = useMe()
  const search = route.useSearch()
  const { tab = 'all', channel, created_by, insight, dashboard, order = 'next_delivery_date' } = search
  const navigate = route.useNavigate()
  const [editing, setEditing] = useState<Subscription | null>(null)
  const { toggle, test, remove, refresh } = useSubscriptionActions()
  const change = (next: Partial<SubscriptionsSearch>) => void navigate({ search: { ...search, ...next } })
  // The dialog, which keeps people on the page, is only just closing.
  const setCreating = (create: boolean) =>
    void navigate({ search: { ...search, create: create || undefined }, replace: true, ignoreBlocker: true })
  useListMemory<SubscriptionsSearch>({
    key: 'subscriptions',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['tab', 'search', 'channel', 'created_by', 'order'],
  })
  // A dialog may have been opened since, which holds other changes of the address back.
  const [text, setText] = useSearchText(search.search, (next) =>
    void navigate({ search: (now) => ({ ...now, search: next }), replace: true, ignoreBlocker: true }),
  )
  const wanted = search.search?.trim() ?? ''
  const person = tab === 'mine' ? me.uuid : created_by
  const query = {
    order,
    ...(insight !== undefined && { insight }),
    ...(dashboard !== undefined && { dashboard }),
    ...(wanted !== '' && { search: wanted }),
    ...(channel !== undefined && { target_type: channel }),
    ...(person !== undefined && { created_by: person }),
    ...((tab === 'dashboard' || tab === 'insight') && { resource_type: tab }),
  }
  const subscriptions = usePages<Subscription>([...subscriptionsKey(teamId), 'list', query], subscriptionsPath(teamId), query)
  const isFiltering = wanted !== '' || channel !== undefined || created_by !== undefined || insight !== undefined || dashboard !== undefined
  const columns: Column<Subscription>[] = [
    {
      id: 'title',
      header: 'Name',
      sortValue: subscriptionName,
      cell: (item) => (
        <Link
          to="/project/$teamId/subscriptions/$subscriptionId"
          params={{ teamId, subscriptionId: item.id }}
          className={`rounded-sm font-medium wrap-anywhere hover:underline ${item.enabled ? '' : 'text-muted'}`}
        >
          {subscriptionName(item)}
        </Link>
      ),
    },
    {
      id: 'type',
      header: 'Type',
      belowOnPhone: true,
      cell: ({ resource_type }) => (
        <Badge>
          <span className="flex items-center gap-1">
            {resource_type === 'insight' ? <ChartLine size={12} aria-hidden /> : <LayoutDashboard size={12} aria-hidden />}
            {capital(resource_type)}
          </span>
        </Badge>
      ),
    },
    { id: 'resource', header: 'Resource', belowOnPhone: true, cell: (item) => <ResourceLink subscription={item} /> },
    {
      id: 'channel',
      header: 'Channel',
      belowOnPhone: true,
      cell: ({ target_type }) => <span className="whitespace-nowrap">{channelLabel(target_type)}</span>,
    },
    {
      id: 'destination',
      header: 'Destination',
      belowOnPhone: true,
      cell: ({ target_type, target_value }) => <DestinationCell type={target_type} value={target_value} />,
    },
    { id: 'summary', header: 'Recurrence', belowOnPhone: true, cell: ({ summary }) => capital(summary) },
    {
      id: 'next_delivery_date',
      header: 'Next delivery',
      align: 'right',
      belowOnPhone: true,
      sortValue: ({ next_delivery_date }) => next_delivery_date,
      cell: ({ enabled, next_delivery_date }) => <TimeAgo value={enabled ? next_delivery_date : null} empty="–" />,
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by: by }) => by?.first_name || by?.email,
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    {
      id: 'created_at',
      header: 'Created',
      belowOnPhone: true,
      sortValue: ({ created_at }) => created_at,
      cell: ({ created_at }) => <TimeAgo value={created_at} />,
    },
    {
      id: 'enabled',
      header: 'Enabled',
      cell: (item) => (
        <Switch
          label={<span className="sr-only">{`${item.enabled ? 'Disable' : 'Enable'} ${subscriptionName(item)}`}</span>}
          checked={item.enabled}
          disabled={item.needs_address || (toggle.isPending && toggle.variables.id === item.id)}
          onChange={(enabled) => toggle.mutate({ id: item.id, enabled })}
        />
      ),
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (item) => (
        <Menu
          align="end"
          trigger={<IconButton size="sm" label={`Actions of ${subscriptionName(item)}`} icon={<Ellipsis size={14} aria-hidden />} />}
        >
          <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => setEditing(item)}>
            Edit subscription
          </MenuItem>
          {item.enabled && (
            <MenuItem icon={<Send size={14} aria-hidden />} disabled={test.isPending} onSelect={() => test.mutate(item)}>
              Test delivery
            </MenuItem>
          )}
          <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => remove.mutate(item)}>
            Delete
          </MenuItem>
        </Menu>
      ),
    },
  ]
  const list = (
    <>
      {(insight !== undefined || dashboard !== undefined) && (
        <div className="mb-4">
          <Banner>
            <div className="flex flex-wrap items-center gap-2">
              <span className="flex-1 basis-60">Only those of one {insight !== undefined ? 'insight' : 'dashboard'} are shown.</span>
              <Button size="sm" onClick={() => change({ insight: undefined, dashboard: undefined })}>
                Show all
              </Button>
            </div>
          </Banner>
        </div>
      )}
      <ListFilters search={text} placeholder="Search by name" onSearch={setText}>
        <div className="flex items-center gap-2">
          <span className="whitespace-nowrap">Filter to:</span>
          <Select
            inline
            aria-label="Channel"
            options={[{ value: ANY, label: 'All channels' }, ...CHANNELS]}
            value={channel ?? ANY}
            onChange={(next) => change({ channel: CHANNELS.find(({ value }) => value === next)?.value })}
          />
        </div>
        {tab !== 'mine' && <CreatedBy value={created_by} onChange={(next) => change({ created_by: next })} />}
      </ListFilters>
      <Panel flush>
        <DataTable
          label="Subscriptions"
          columns={columns}
          rows={subscriptions.rows}
          rowKey={({ id }) => id}
          error={subscriptions.error}
          onRetry={subscriptions.refetch}
          more={subscriptions.more}
          sort={{ column: order.replace('-', ''), descending: order.startsWith('-') }}
          onSortChange={({ column, descending }) =>
            change({ order: `${descending ? '-' : ''}${column}` as SubscriptionsSearch['order'] })
          }
          empty={
            isFiltering ? (
              <EmptyState title="No subscriptions match your filters" />
            ) : (
              <EmptyState
                title="No subscriptions yet"
                action={
                  <Button variant="primary" onClick={() => setCreating(true)}>
                    New subscription
                  </Button>
                }
              >
                Get an insight or a dashboard by e-mail, in Slack or in Microsoft Teams, such as every Monday.
              </EmptyState>
            )
          }
        />
      </Panel>
    </>
  )
  return (
    <>
      <SceneHeader
        name="Subscriptions"
        canEdit={false}
        icon={<Mail size={18} aria-hidden />}
        description="Send insights and dashboards to people and chats on a schedule."
        actions={
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
            New subscription
          </Button>
        }
      />
      <Tabs
        label="Which subscriptions"
        value={tab}
        onChange={(next) => change({ tab: next === 'all' ? undefined : next })}
        tabs={TABS.map((one) => ({ ...one, content: one.value === tab && list }))}
      />
      {search.create === true && (
        <SubscriptionDialog
          subscription={null}
          onClose={() => setCreating(false)}
          onSaved={({ id }) => {
            void refresh()
            toast.success('Subscription created')
            void navigate({
              to: '/project/$teamId/subscriptions/$subscriptionId',
              params: { teamId, subscriptionId: id },
              // Back leads to the list without the form.
              replace: true,
              ignoreBlocker: true,
            })
          }}
        />
      )}
      {editing && (
        <SubscriptionDialog
          subscription={editing}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null)
            void refresh()
            toast.success('Subscription saved')
          }}
        />
      )}
    </>
  )
}
