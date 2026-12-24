import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { getRouteApi, useNavigate } from '@tanstack/react-router'
import { Send } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { BackLink } from '@/components/back-link'
import { MovedNote, SlackAddress } from '@/components/moved-note'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'

import {
  channelLabel,
  DELIVERIES,
  deliveriesQuery,
  type Subscription,
  type SubscriptionDelivery,
  subscriptionQuery,
  updateSubscription,
} from './api'
import { DestinationCell } from './destination-cell'
import { capital } from './recurrence'
import { DeliveryBadge, SentBadge } from './status'
import { subscriptionName, useSubscriptionActions } from './subscription-actions'
import { SubscriptionDialog } from './subscription-form'
import { ResourceLink } from './subscriptions-page'

const route = getRouteApi('/signed-in/project/$teamId/subscriptions/$subscriptionId')

/** One subscription, and what it has sent. */
export function SubscriptionPage() {
  const teamId = useTeamId()
  const { subscriptionId } = route.useParams()
  const subscription = useQuery(subscriptionQuery(teamId, subscriptionId))
  const back = (
    <BackLink to={`/project/${teamId}/subscriptions`} memoryKey="subscriptions">
      Subscriptions
    </BackLink>
  )
  if (!subscription.data) {
    return (
      <>
        <PageHeader title="Subscription" back={back} />
        {subscription.error ? <ErrorState error={subscription.error} onRetry={() => void subscription.refetch()} /> : <LoadingState />}
      </>
    )
  }
  return <Details key={subscriptionId} subscription={subscription.data} back={back} />
}

function Details({ subscription, back }: { subscription: Subscription; back: ReactNode }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [editing, setEditing] = useState(false)
  const { toggle, test, remove, refresh } = useSubscriptionActions()
  const finish = useMutation({
    mutationFn: (target_value: string) =>
      updateSubscription(teamId, subscription.id, { target_type: 'slack', target_value, enabled: true, send_test_now: false }),
    onSuccess: async () => {
      await refresh()
      toast.success('Subscription switched on')
    },
  })
  const { enabled, needs_address, moved_note } = subscription
  const facts: { label: string; value: ReactNode }[] = [
    { label: capital(subscription.resource_type), value: <ResourceLink subscription={subscription} /> },
    { label: 'Channel', value: channelLabel(subscription.target_type) },
    { label: 'Destination', value: <DestinationCell type={subscription.target_type} value={subscription.target_value} /> },
    { label: 'Recurrence', value: capital(subscription.summary) },
    { label: 'Next delivery', value: <TimeAgo value={enabled ? subscription.next_delivery_date : null} empty="–" /> },
    { label: 'Created by', value: subscription.created_by?.first_name || subscription.created_by?.email || '–' },
    { label: 'Created', value: <TimeAgo value={subscription.created_at} /> },
    ...(subscription.message ? [{ label: 'Message', value: <span className="whitespace-pre-line">{subscription.message}</span> }] : []),
  ]
  return (
    <>
      <PageHeader
        title={subscriptionName(subscription)}
        back={back}
        actions={
          <>
            <Switch
              label={enabled ? 'Enabled' : 'Disabled'}
              checked={enabled}
              disabled={toggle.isPending || needs_address}
              onChange={(next) => toggle.mutate({ id: subscription.id, enabled: next })}
            />
            <Button onClick={() => setEditing(true)}>Edit subscription</Button>
            <Button variant="primary" disabled={!enabled} loading={test.isPending} onClick={() => test.mutate(subscription)}>
              Test delivery
            </Button>
            <Button
              variant="danger"
              loading={remove.isPending}
              onClick={() =>
                remove.mutate(subscription, { onSuccess: () => void navigate({ to: '/project/$teamId/subscriptions', params: { teamId } }) })
              }
            >
              Delete
            </Button>
          </>
        }
      />
      <div className="flex flex-col gap-6">
        {moved_note !== null && (
          <MovedNote
            note={moved_note}
            {...(!needs_address && { start: () => toggle.mutate({ id: subscription.id, enabled: true }) })}
            pending={toggle.isPending}
          >
            {needs_address && (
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
        <dl className={cx('grid gap-x-10 gap-y-4 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4', !enabled && 'opacity-60')}>
          {facts.map(({ label, value }) => (
            <div key={label} className="min-w-0">
              <dt className="text-muted">{label}</dt>
              <dd className="font-medium wrap-anywhere">{value}</dd>
            </div>
          ))}
        </dl>
        <Deliveries subscription={subscription} onTest={() => test.mutate(subscription)} isTesting={test.isPending} />
      </div>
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
    </>
  )
}

const TRIGGERS: Record<string, string> = { scheduled: 'Scheduled', manual: 'Manual', subscription_update: 'Subscription update' }

const ALL = 'all'
const STATUSES = [
  { value: ALL, label: 'All statuses' },
  { value: 'starting', label: 'Starting' },
  { value: 'completed', label: 'Completed' },
  { value: 'failed', label: 'Failed' },
  { value: 'skipped', label: 'Skipped' },
] as const

const COLUMNS: Column<SubscriptionDelivery>[] = [
  { id: 'created', header: 'Created', cell: ({ created_at }) => <TimeAgo value={created_at} /> },
  {
    id: 'status',
    header: 'Status',
    cell: ({ status, error, recipient_results }) => (
      <div className="flex flex-col items-start gap-1">
        <DeliveryBadge status={status} />
        {error?.message && <span className="text-xs wrap-anywhere text-muted">{error.message}</span>}
        {recipient_results
          .filter((result) => result.status !== 'success')
          .map((result) => (
            <span key={result.recipient} className="flex flex-wrap items-center gap-2 text-xs">
              <SentBadge status={result.status} />
              <span className="wrap-anywhere">{result.recipient}</span>
              {result.error && <span className="wrap-anywhere text-muted">{result.error}</span>}
            </span>
          ))}
      </div>
    ),
  },
  { id: 'trigger', header: 'Trigger', belowOnPhone: true, cell: ({ trigger_type }) => TRIGGERS[trigger_type] ?? capital(trigger_type.replaceAll('_', ' ')) },
  { id: 'channel', header: 'Channel', belowOnPhone: true, cell: ({ target_type }) => channelLabel(target_type) },
  {
    id: 'destination',
    header: 'Destination',
    belowOnPhone: true,
    cell: ({ target_type, target_value }) => <DestinationCell type={target_type} value={target_value} />,
  },
  { id: 'scheduled', header: 'Scheduled', belowOnPhone: true, cell: ({ scheduled_at }) => <TimeAgo value={scheduled_at} empty="–" /> },
  { id: 'finished', header: 'Finished', belowOnPhone: true, cell: ({ finished_at }) => <TimeAgo value={finished_at} empty="–" /> },
]

function Deliveries({ subscription: { id, enabled }, onTest, isTesting }: { subscription: Subscription; onTest: () => void; isTesting: boolean }) {
  const teamId = useTeamId()
  const [status, setStatus] = useState<(typeof STATUSES)[number]['value']>(ALL)
  const [offset, setOffset] = useState(0)
  const deliveries = useQuery({
    ...deliveriesQuery(teamId, id, status === ALL ? undefined : status, offset),
    placeholderData: keepPreviousData,
  })
  const { data } = deliveries
  const isEmpty = data?.count === 0 && status === ALL
  return (
    <section aria-label="Delivery history" className="flex flex-col gap-2 border-t border-line pt-6">
      <div className="flex min-h-8 flex-wrap items-end justify-between gap-2">
        <h2 className="text-lg font-semibold">Delivery history</h2>
        {!isEmpty && (
          <div className="flex items-center gap-2">
            <span className="text-muted">Status</span>
            <Select
              inline
              aria-label="Status"
              options={STATUSES}
              value={status}
              onChange={(next) => {
                setStatus(next)
                setOffset(0)
              }}
            />
          </div>
        )}
      </div>
      {isEmpty ? (
        <div className="rounded-lg border border-dashed border-line">
          <EmptyState
            icon={<Send size={20} aria-hidden />}
            title="No deliveries yet"
            action={
              enabled && (
                <Button variant="primary" loading={isTesting} onClick={onTest}>
                  Test delivery
                </Button>
              )
            }
          >
            {enabled
              ? 'Send a test delivery to verify this subscription and see it listed here.'
              : 'Deliveries will show here after this subscription runs.'}
          </EmptyState>
        </div>
      ) : (
        <Panel flush>
          <DataTable
            label="Deliveries"
            columns={COLUMNS}
            rows={data?.results}
            rowKey={(delivery) => delivery.id}
            error={deliveries.error}
            onRetry={() => void deliveries.refetch()}
            empty={<EmptyState title="No deliveries match this filter" />}
          />
        </Panel>
      )}
      {data && data.count > DELIVERIES && (
        <div className="flex items-center justify-end gap-2 text-muted">
          <span>
            {offset + 1}–{Math.min(offset + DELIVERIES, data.count)} of {data.count} deliveries
          </span>
          <Button size="sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - DELIVERIES))}>
            Previous
          </Button>
          <Button size="sm" disabled={offset + DELIVERIES >= data.count} onClick={() => setOffset(offset + DELIVERIES)}>
            Next
          </Button>
        </div>
      )}
    </section>
  )
}
