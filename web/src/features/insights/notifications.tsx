import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { channelLabel, type Subscription, subscriptionsKey, subscriptionsPath } from '@/features/alerts/api'
import { DestinationCell } from '@/features/alerts/destination-cell'
import { subscriptionName, useSubscriptionActions } from '@/features/alerts/subscription-actions'
import { SubscriptionDialog } from '@/features/alerts/subscription-form'
import { ResourceLink } from '@/features/alerts/subscriptions-page'

/** Which insights are sent to whom, as a tab of the list. */
export function Notifications() {
  const teamId = useTeamId()
  const query = { resource_type: 'insight', order: 'next_delivery_date' }
  const { rows, error, refetch, more } = usePages<Subscription>([...subscriptionsKey(teamId), 'list', query], subscriptionsPath(teamId), query)
  const { toggle, test, remove, refresh } = useSubscriptionActions()
  const [editing, setEditing] = useState<Subscription | null>(null)
  const columns: Column<Subscription>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (item) => (
        <Link to="/project/$teamId/subscriptions/$subscriptionId" params={{ teamId, subscriptionId: item.id }} className="font-medium wrap-anywhere hover:underline">
          {subscriptionName(item)}
        </Link>
      ),
    },
    { id: 'insight', header: 'Insight', belowOnPhone: true, cell: (item) => <ResourceLink subscription={item} /> },
    { id: 'channel', header: 'Channel', belowOnPhone: true, cell: ({ target_type }) => channelLabel(target_type) },
    { id: 'destination', header: 'Destination', belowOnPhone: true, cell: ({ target_type, target_value }) => <DestinationCell type={target_type} value={target_value} /> },
    { id: 'summary', header: 'Recurrence', belowOnPhone: true, cell: ({ summary }) => `${summary.charAt(0).toUpperCase()}${summary.slice(1)}` },
    { id: 'next', header: 'Next delivery', align: 'right', belowOnPhone: true, cell: ({ enabled, next_delivery_date }) => <TimeAgo value={enabled ? next_delivery_date : null} empty="–" /> },
    {
      id: 'enabled',
      header: 'Enabled',
      cell: (item) => (
        <Switch
          label={<span className="sr-only">{`${item.enabled ? 'Disable' : 'Enable'} ${subscriptionName(item)}`}</span>}
          checked={item.enabled}
          disabled={item.needs_address || toggle.isPending}
          onChange={(enabled) => toggle.mutate({ id: item.id, enabled })}
        />
      ),
    },
  ]
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2 pb-3">
        <p className="text-muted">Insights that are sent to people and chats on a schedule. Make a new one with “Subscribe” on an insight.</p>
        <LinkButton size="sm" to="/project/$teamId/subscriptions" params={{ teamId }}>
          All subscriptions
        </LinkButton>
      </div>
      <Panel flush>
        <DataTable
          label="Notifications"
          columns={columns}
          rows={rows}
          rowKey={({ id }) => id}
          error={error}
          onRetry={refetch}
          more={more}
          rowMenu={(item) => [
            { label: 'Edit', onSelect: () => setEditing(item) },
            item.enabled && { label: 'Test delivery', onSelect: () => test.mutate(item) },
            { label: 'Delete', danger: true, separator: true, onSelect: () => remove.mutate(item) },
          ]}
          empty={<EmptyState title="Nothing is sent yet">Open an insight and press “Subscribe”.</EmptyState>}
        />
      </Panel>
      {editing && (
        <SubscriptionDialog
          subscription={editing}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null)
            void refresh()
          }}
        />
      )}
    </>
  )
}
