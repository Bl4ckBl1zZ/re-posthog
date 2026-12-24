import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { AlertDialog } from './alert-form'
import { type Alert, alertsKey, insightAlertsQuery, isOnLogs, watchedInsightQuery } from './api'
import { StateBadge } from './status'
import { describeAlert } from './summary'
import { SummaryView } from './summary-view'
import { kindOf, whyNoAlerts } from './values'

interface ManageAlertsProps {
  insightId: number
  onClose: () => void
  /** What is open at the start: the list, a new one, or the one with this id. */
  start?: string | undefined
  /** For pages that keep in the address what is open. */
  onOpen?: ((open: string | undefined) => void) | undefined
}

/** The alerts of one insight, and the way to a new one. */
export function ManageAlerts({ insightId, onClose, start, onOpen }: ManageAlertsProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const alerts = useQuery(insightAlertsQuery(teamId, insightId))
  const insight = useQuery(watchedInsightQuery(teamId, insightId))
  const navigate = useNavigate()
  const [open, setOpen] = useState(start)
  const show = (next: string | undefined) => {
    setOpen(next)
    onOpen?.(next)
  }
  const alert = alerts.data?.find(({ id }) => id === open)
  const saved = (title: string) => {
    show(undefined)
    void client.invalidateQueries({ queryKey: alertsKey(teamId) })
    toast.success(title)
  }
  if (open === 'new' && insight.data) {
    return <AlertDialog alert={null} source={insight.data} onClose={() => show(undefined)} onSaved={() => saved('Alert created')} />
  }
  if (alert) {
    return (
      <AlertDialog
        alert={alert}
        onClose={() => show(undefined)}
        onSaved={() => saved('Alert saved')}
        onDeleted={() => show(undefined)}
      />
    )
  }
  const canWatch = insight.data !== undefined && kindOf(insight.data.query) !== null
  const error = alerts.error ?? insight.error
  return (
    <Dialog
      open
      onOpenChange={(next) => !next && onClose()}
      title="Manage alerts"
      description={
        <>
          An alert checks this insight again and again, and tells you when its conditions are met.{' '}
          <Link to="/project/$teamId/alerts" params={{ teamId }} className="text-accent hover:underline">
            View all your alerts
          </Link>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {error && !alerts.data ? (
          <ErrorState error={error} onRetry={() => void Promise.all([alerts.refetch(), insight.refetch()])} />
        ) : !alerts.data ? (
          <LoadingState />
        ) : alerts.data.length === 0 ? (
          <div className="flex flex-col items-center gap-1 py-6 text-center">
            <h3 className="text-base font-semibold">There are no alerts for this insight</h3>
            <p className="text-muted">Once alerts are created they will display here.</p>
          </div>
        ) : (
          <>
            <p className="font-medium">{plural(alerts.data.length, 'alert')}</p>
            <ul aria-label="Alerts" className="flex flex-col gap-2">
              {alerts.data.map((item) => (
                <li key={item.id}>
                  <AlertCard alert={item} onOpen={() => {
                      // It has a form of its own, which knows the filters of the logs.
                      if (isOnLogs(item)) void navigate({ to: '/project/$teamId/logs/alerts/$alertId', params: { teamId, alertId: item.id } })
                      else show(item.id)
                    }} />
                </li>
              ))}
            </ul>
          </>
        )}
        {insight.data && !canWatch && <p className="text-muted">{whyNoAlerts(insight.data.query)}</p>}
        <DialogActions>
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" disabled={!canWatch} onClick={() => show('new')}>
            New alert
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

function AlertCard({ alert, onOpen }: { alert: Alert; onOpen: () => void }) {
  const name = alert.name || 'Untitled alert'
  return (
    <button type="button" aria-label={`Open ${name}`} onClick={onOpen} className="block w-full rounded-md hover:bg-sunken">
      <SummaryView
        summary={describeAlert(alert, alert.subscribed_users.length, alert.destination_count)}
        header={
          <span className="flex items-center justify-between gap-3">
            <span className="min-w-0 truncate font-medium">{name}</span>
            <StateBadge state={alert.state} enabled={alert.enabled} />
          </span>
        }
        footer={
          <>
            Created <TimeAgo value={alert.created_at} />
            {alert.created_by && ` by ${alert.created_by.first_name || alert.created_by.email}`}
          </>
        }
      />
    </button>
  )
}
