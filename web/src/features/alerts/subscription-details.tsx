import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { MovedNote, SlackAddress } from '@/components/moved-note'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import {
  deliveriesQuery,
  type Subscription,
  subscriptionQuery,
  subscriptionsKey,
  testSubscription,
  updateSubscription,
} from './api'
import { SentBadge } from './status'
import { SubscriptionDialog } from './subscription-form'

const TRIGGERS: Record<string, string> = {
  scheduled: 'As planned',
  manual: 'By hand',
  subscription_update: 'After a change',
}

export function SubscriptionDetails({ id, onDeleted }: { id: number; onDeleted: () => void }) {
  const subscription = useQuery(subscriptionQuery(useTeamId(), id))
  if (subscription.error && !subscription.data) {
    return <ErrorState error={subscription.error} onRetry={() => void subscription.refetch()} />
  }
  if (!subscription.data) return <LoadingState />
  return <Details subscription={subscription.data} onDeleted={onDeleted} />
}

function Details({ subscription, onDeleted }: { subscription: Subscription; onDeleted: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const deliveries = useQuery(deliveriesQuery(teamId, subscription.id))
  const [editing, setEditing] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const refresh = () => queryClient.invalidateQueries({ queryKey: subscriptionsKey(teamId) })
  const failed = (error: Error) => void toast.error(error.message)
  const change = useMutation({
    mutationFn: (enabled: boolean) => updateSubscription(teamId, subscription.id, { enabled, send_test_now: false }),
    onSuccess: refresh,
    onError: failed,
  })
  const finish = useMutation({
    mutationFn: (target_value: string) =>
      updateSubscription(teamId, subscription.id, {
        target_type: 'slack',
        target_value,
        enabled: true,
        send_test_now: false,
      }),
    onSuccess: async () => {
      await refresh()
      toast.success('Subscription switched on')
    },
  })
  const test = useMutation({
    mutationFn: () => testSubscription(teamId, subscription.id),
    onSuccess: async () => {
      toast.success('It is on its way')
      await refresh()
    },
    onError: failed,
  })
  const remove = useMutation({
    mutationFn: () => updateSubscription(teamId, subscription.id, { deleted: true }),
    onSuccess: async () => {
      onDeleted()
      await refresh()
      toast.success('Subscription deleted')
    },
  })
  const sent = deliveries.data?.results
  return (
    <div className="flex flex-col gap-6">
      {subscription.moved_note !== null && (
        <MovedNote
          note={subscription.moved_note}
          {...(!subscription.needs_address && { start: () => change.mutate(true) })}
          pending={change.isPending}
        >
          {subscription.needs_address && (
            <SlackAddress
              channel={subscription.target_value}
              action="Save and switch on"
              save={finish.mutate}
              pending={finish.isPending}
              error={finish.error}
            />
          )}
        </MovedNote>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" loading={test.isPending} disabled={!subscription.enabled} onClick={() => test.mutate()}>
          Send one now
        </Button>
        <Button size="sm" onClick={() => setEditing(true)}>
          Change
        </Button>
        <IconButton
          size="sm"
          label="Delete subscription"
          icon={<Trash2 size={14} aria-hidden />}
          onClick={() => setDeleting(true)}
        />
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
        <dt className="text-muted">{subscription.resource_type === 'insight' ? 'Insight' : 'Dashboard'}</dt>
        <dd className="wrap-anywhere">{subscription.resource_name ?? 'Deleted'}</dd>
        <dt className="text-muted">{subscription.target_type === 'email' ? 'E-mail to' : 'Slack'}</dt>
        <dd className="wrap-anywhere">{subscription.target_value.replaceAll(',', ', ')}</dd>
        <dt className="text-muted">When</dt>
        <dd>{subscription.summary}</dd>
        <dt className="text-muted">Next one</dt>
        <dd>{subscription.enabled ? <TimeAgo value={subscription.next_delivery_date} empty="None" /> : 'None'}</dd>
      </dl>
      <Switch
        label="On"
        hint="Nothing is sent while it is off."
        checked={subscription.enabled}
        disabled={change.isPending || subscription.needs_address}
        onChange={change.mutate}
      />
      <section>
        <h3 className="pb-2 font-semibold">History</h3>
        {deliveries.error && !sent && <ErrorState error={deliveries.error} onRetry={() => void deliveries.refetch()} />}
        {sent?.length === 0 && <p className="text-muted">Nothing was sent yet.</p>}
        {sent && sent.length > 0 && (
          <ul className="divide-y divide-line border-y border-line" aria-label="History">
            {sent.map((delivery) => (
              <li key={delivery.id} className="flex flex-col gap-1 py-2">
                <div className="flex items-center gap-2">
                  <SentBadge status={delivery.status} />
                  <span>{TRIGGERS[delivery.trigger_type] ?? delivery.trigger_type}</span>
                  <span className="ml-auto text-muted">
                    <TimeAgo value={delivery.created_at} />
                  </span>
                </div>
                {delivery.error?.message && <p className="text-muted">{delivery.error.message}</p>}
                {delivery.recipient_results
                  .filter(({ status }) => status !== 'success')
                  .map(({ recipient, status, error }) => (
                    <p key={recipient} className="flex flex-wrap items-center gap-2 text-xs">
                      <SentBadge status={status} />
                      <span className="wrap-anywhere">{recipient}</span>
                      {error && <span className="text-muted">{error}</span>}
                    </p>
                  ))}
              </li>
            ))}
          </ul>
        )}
      </section>
      {editing && (
        <SubscriptionDialog
          subscription={subscription}
          onClose={() => setEditing(false)}
          onSaved={() => {
            setEditing(false)
            void refresh()
            toast.success('Subscription saved')
          }}
        />
      )}
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title="Delete this subscription?"
        confirmLabel="Delete subscription"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        Nobody gets these messages any more.
      </ConfirmDialog>
    </div>
  )
}
