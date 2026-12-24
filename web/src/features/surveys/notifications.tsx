import { Button } from '@/components/button'
import { AlertButton } from '@/features/alerts/alert-button'
import { NotificationList } from '@/features/errors/notification-list'

import { ANSWERED } from './routes'

/** Messages about new answers: of one survey, or of all. */
export function Notifications({ surveyId }: { surveyId?: string }) {
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-3">
        <p className="min-w-0 flex-1 basis-64 text-muted">
          Messages to Slack, Discord, Teams, email or your own server when somebody answers {surveyId === undefined ? 'any survey' : 'this survey'}.
        </p>
        <AlertButton
          source="surveys"
          {...(surveyId !== undefined && { filter: { survey: surveyId } })}
          render={(open) => (
            <Button variant="primary" onClick={open}>
              New notification
            </Button>
          )}
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <NotificationList
          triggers={ANSWERED}
          {...(surveyId !== undefined && { only: { property: '$survey_id', value: surveyId } })}
          empty="Nobody is told about answers yet."
        />
      </div>
    </div>
  )
}
