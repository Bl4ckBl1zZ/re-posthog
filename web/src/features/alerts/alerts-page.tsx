import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { Bell, Mail, Plus } from 'lucide-react'
import { useState } from 'react'

import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { PageHeader, Panel } from '@/components/page'
import { SidePanel } from '@/components/side-panel'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatNumber } from '@/lib/format'

import { AlertDetails } from './alert-details'
import { AlertDialog } from './alert-form'
import { type Alert, alertsKey, alertsPath, type Subscription, subscriptionsKey, subscriptionsPath } from './api'
import { StateBadge } from './status'
import { SubscriptionDetails } from './subscription-details'
import { SubscriptionDialog } from './subscription-form'

const route = getRouteApi('/signed-in/project/$teamId/alerts')

const ALERTS: Column<Alert>[] = [
  {
    id: 'name',
    header: 'Name',
    cell: (alert) => <span className="font-medium wrap-anywhere">{alert.name || 'Untitled alert'}</span>,
  },
  { id: 'state', header: 'State', cell: (alert) => <StateBadge state={alert.state} enabled={alert.enabled} /> },
  { id: 'insight', header: 'Insight', belowOnPhone: true, cell: (alert) => alert.insight_display_name },
  {
    id: 'value',
    header: 'Last value',
    align: 'right',
    belowOnPhone: true,
    cell: (alert) => (alert.last_value === null ? '' : formatNumber(alert.last_value)),
  },
  { id: 'checked', header: 'Last check', belowOnPhone: true, cell: (alert) => <TimeAgo value={alert.last_checked_at} /> },
]

const SUBSCRIPTIONS: Column<Subscription>[] = [
  {
    id: 'name',
    header: 'Name',
    cell: (item) => <span className="font-medium wrap-anywhere">{item.title || (item.resource_name ?? 'Deleted')}</span>,
  },
  { id: 'to', header: 'To', belowOnPhone: true, cell: (item) => item.target_value.replaceAll(',', ', ') },
  { id: 'when', header: 'When', belowOnPhone: true, cell: (item) => item.summary },
  {
    id: 'next',
    header: 'Next one',
    cell: (item) => (item.enabled ? <TimeAgo value={item.next_delivery_date} empty="None" /> : <Badge>Off</Badge>),
  },
]

export function AlertsPage() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const { tab = 'alerts', alert, subscription, insight, dashboard } = route.useSearch()
  const navigate = route.useNavigate()
  const [creating, setCreating] = useState(false)
  const isAlerts = tab === 'alerts'
  const query = { ...(insight !== undefined && { insight }), ...(dashboard !== undefined && { dashboard }) }
  const alerts = usePages<Alert>([...alertsKey(teamId), 'list', query], alertsPath(teamId), query)
  const subscriptions = usePages<Subscription>(
    [...subscriptionsKey(teamId), 'list', query],
    subscriptionsPath(teamId),
    query,
  )
  const show = (next: { alert?: string; subscription?: number }) =>
    // The dialog for a new one, which keeps people on the page, is only just closing.
    void navigate({ search: { tab, insight, dashboard, ...next }, ignoreBlocker: true })
  const close = () => show({})
  const openAlert = alerts.rows?.find(({ id }) => id === alert)
  const openSubscription = subscriptions.rows?.find(({ id }) => id === subscription)

  return (
    <>
      <PageHeader
        title="Alerts"
        description="Get a message when a number changes, or regularly."
        actions={
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
            {isAlerts ? 'New alert' : 'New subscription'}
          </Button>
        }
      />
      {(insight !== undefined || dashboard !== undefined) && (
        <Banner>
          <div className="flex flex-wrap items-center gap-2">
            <span className="flex-1 basis-60">
              Only those of one {insight !== undefined ? 'insight' : 'dashboard'} are shown.
            </span>
            <Button size="sm" onClick={() => void navigate({ search: { tab } })}>
              Show all
            </Button>
          </div>
        </Banner>
      )}
      <Tabs
        label="Kind of message"
        value={tab}
        onChange={(next) => void navigate({ search: { tab: next, insight, dashboard } })}
        tabs={[
          {
            value: 'alerts',
            label: 'Alerts',
            content: (
              <Panel flush>
                <DataTable
                  label="Alerts"
                  columns={ALERTS}
                  rows={alerts.rows}
                  rowKey={({ id }) => id}
                  error={alerts.error}
                  onRetry={alerts.refetch}
                  more={alerts.more}
                  selectedKey={alert ?? null}
                  rowLink={({ id }) =>
                    linkOptions({ to: '/project/$teamId/alerts', params: { teamId }, search: { tab, insight, dashboard, alert: id } })
                  }
                  empty={
                    <EmptyState icon={<Bell size={20} aria-hidden />} title="No alerts yet">
                      An alert watches a number and tells you when it leaves its limits, rises, falls or looks unusual.
                    </EmptyState>
                  }
                />
              </Panel>
            ),
          },
          {
            value: 'subscriptions',
            label: 'Subscriptions',
            content: (
              <Panel flush>
                <DataTable
                  label="Subscriptions"
                  columns={SUBSCRIPTIONS}
                  rows={subscriptions.rows}
                  rowKey={({ id }) => id}
                  error={subscriptions.error}
                  onRetry={subscriptions.refetch}
                  more={subscriptions.more}
                  selectedKey={subscription ?? null}
                  rowLink={({ id }) =>
                    linkOptions({
                      to: '/project/$teamId/alerts',
                      params: { teamId },
                      search: { tab, insight, dashboard, subscription: id },
                    })
                  }
                  empty={
                    <EmptyState icon={<Mail size={20} aria-hidden />} title="No subscriptions yet">
                      A subscription sends an insight or a dashboard by e-mail or to Slack, such as every Monday.
                    </EmptyState>
                  }
                />
              </Panel>
            ),
          },
        ]}
      />
      <SidePanel
        open={alert !== undefined || subscription !== undefined}
        onClose={close}
        title={
          alert !== undefined
            ? openAlert?.name || 'Alert'
            : openSubscription?.title || (openSubscription?.resource_name ?? 'Subscription')
        }
        contentKey={alert ?? subscription ?? ''}
      >
        {alert !== undefined && <AlertDetails id={alert} onDeleted={close} />}
        {alert === undefined && subscription !== undefined && <SubscriptionDetails id={subscription} onDeleted={close} />}
      </SidePanel>
      {creating && isAlerts && (
        <AlertDialog
          alert={null}
          onClose={() => setCreating(false)}
          onSaved={({ id }) => {
            setCreating(false)
            void queryClient.invalidateQueries({ queryKey: alertsKey(teamId) })
            toast.success('Alert created')
            show({ alert: id })
          }}
        />
      )}
      {creating && !isAlerts && (
        <SubscriptionDialog
          subscription={null}
          onClose={() => setCreating(false)}
          onSaved={({ id }) => {
            setCreating(false)
            void queryClient.invalidateQueries({ queryKey: subscriptionsKey(teamId) })
            toast.success('Subscription created')
            show({ subscription: id })
          }}
        />
      )}
    </>
  )
}
