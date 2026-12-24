import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Ellipsis, Mail, Pause, Play, Send, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Menu, MenuItem } from '@/components/menu'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { channelLabel, type Subscription, subscriptionsOfQuery } from './api'
import { capital } from './recurrence'
import { subscriptionName, useSubscriptionActions } from './subscription-actions'
import { SubscriptionDialog } from './subscription-form'

interface ManageSubscriptionsProps {
  kind: 'insight' | 'dashboard'
  id: number
  name: string
  onClose: () => void
  /** What is open at the start: the list, a new one, or the one with this id. */
  start?: number | 'new' | undefined
}

/** The subscriptions of an insight or a dashboard, and the way to a new one. */
export function ManageSubscriptions({ kind, id, name, onClose, start }: ManageSubscriptionsProps) {
  const teamId = useTeamId()
  const [open, setOpen] = useState(start)
  const actions = useSubscriptionActions()
  const subscriptions = useQuery(subscriptionsOfQuery(teamId, kind, id))
  // Those that are off stand at the end.
  const rows = subscriptions.data?.toSorted((a, b) => Number(b.enabled) - Number(a.enabled))
  const chosen = rows?.find((item) => item.id === open)
  if (open === 'new' || chosen) {
    return (
      <SubscriptionDialog
        subscription={chosen ?? null}
        source={{ kind, id, name }}
        onClose={() => setOpen(undefined)}
        onSaved={() => {
          setOpen(undefined)
          void actions.refresh()
          toast.success(chosen ? 'Subscription saved' : 'Subscription created')
        }}
      />
    )
  }
  return (
    <Dialog
      open
      onOpenChange={(next) => !next && onClose()}
      title="Subscriptions"
      description={
        <>
          Send this {kind} to people and chats on a schedule.{' '}
          <Link to="/project/$teamId/subscriptions" params={{ teamId }} className="text-accent hover:underline">
            View all subscriptions
          </Link>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {subscriptions.error && !rows ? (
          <ErrorState error={subscriptions.error} onRetry={() => void subscriptions.refetch()} />
        ) : !rows ? (
          <LoadingState />
        ) : rows.length === 0 ? (
          <EmptyState
            icon={<Mail size={20} aria-hidden />}
            title={`${capital(kind)} subscriptions`}
            action={
              <Button variant="primary" onClick={() => setOpen('new')}>
                Create subscription
              </Button>
            }
          >
            Send the current numbers of this {kind} by e-mail, to Slack or to Microsoft Teams on a schedule.
          </EmptyState>
        ) : (
          <ul aria-label="Subscriptions" className="flex flex-col gap-2">
            {rows.map((item) => (
              <li key={item.id}>
                <Card item={item} actions={actions} onOpen={() => setOpen(item.id)} />
              </li>
            ))}
          </ul>
        )}
        <DialogActions>
          <Button onClick={onClose}>Close</Button>
          {rows && rows.length > 0 && (
            <Button variant="primary" onClick={() => setOpen('new')}>
              New subscription
            </Button>
          )}
        </DialogActions>
      </div>
    </Dialog>
  )
}

function Card({ item, actions: { toggle, test, remove }, onOpen }: { item: Subscription; actions: ReturnType<typeof useSubscriptionActions>; onOpen: () => void }) {
  const name = subscriptionName(item)
  const { enabled, created_by } = item
  const addresses = item.target_type === 'email' ? item.target_value.split(',') : [item.target_value]
  return (
    <div className="relative">
      <button
        type="button"
        aria-label={`Open ${name}`}
        onClick={onOpen}
        className="flex w-full flex-col gap-1 rounded-md border border-line bg-surface p-3 text-left hover:bg-sunken"
      >
        <span className="flex w-full items-center justify-between gap-4 pr-9">
          <span className="flex min-w-0 items-center gap-2">
            <span className={enabled ? 'truncate font-medium' : 'truncate font-medium text-muted'}>{name}</span>
            {!enabled && <Badge tone="danger">Disabled</Badge>}
          </span>
          <span className="max-w-48 shrink-0 truncate text-xs text-muted">
            {channelLabel(item.target_type)}: {addresses[0]}
            {addresses.length > 1 && ` +${addresses.length - 1}`}
          </span>
        </span>
        <span className="text-xs text-muted">
          {capital(item.summary)}
          {item.dashboard_export_insights.length > 0 && ` · ${plural(item.dashboard_export_insights.length, 'insight')}`}
        </span>
        <span className="flex w-full flex-wrap justify-between gap-x-3 text-xs text-muted">
          <span>{enabled && item.next_delivery_date && <>Next delivery: <TimeAgo value={item.next_delivery_date} /></>}</span>
          {created_by && <span>Created by {created_by.first_name || created_by.email}</span>}
        </span>
      </button>
      <div className="absolute top-2 right-2">
        <Menu align="end" trigger={<IconButton size="sm" label={`Actions of ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>
          <MenuItem
            icon={enabled ? <Pause size={14} aria-hidden /> : <Play size={14} aria-hidden />}
            disabled={item.needs_address}
            onSelect={() => toggle.mutate({ id: item.id, enabled: !enabled })}
          >
            {enabled ? 'Disable subscription' : 'Enable subscription'}
          </MenuItem>
          {enabled && (
            <MenuItem icon={<Send size={14} aria-hidden />} disabled={test.isPending} onSelect={() => test.mutate(item)}>
              Test delivery
            </MenuItem>
          )}
          <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => remove.mutate(item)}>
            Delete subscription
          </MenuItem>
        </Menu>
      </div>
    </div>
  )
}
