import { AlertButton } from '@/features/alerts/alert-button'
import { Button } from '@/components/button'

import { NotificationList } from './notification-list'
import { SectionHead } from './section-head'

export const ISSUE_EVENTS = [
  { value: '$error_tracking_issue_created', label: 'An issue is created' },
  { value: '$error_tracking_issue_reopened', label: 'An issue is reopened' },
  { value: '$error_tracking_issue_spiking', label: 'An issue is spiking' },
] as const

export function Alerting() {
  return (
    <>
      <SectionHead
        title="Alerting"
        actions={
          <AlertButton
            source="errors"
            render={(open) => (
              <Button variant="primary" onClick={open}>
                New notification
              </Button>
            )}
          />
        }
      >
        Messages to Slack, Discord, Teams, email or your own server when an issue is created, comes back or spikes.
      </SectionHead>
      <div className="rounded-lg border border-line bg-surface">
        <NotificationList triggers={ISSUE_EVENTS} empty="Nobody is told about issues yet." />
      </div>
    </>
  )
}
