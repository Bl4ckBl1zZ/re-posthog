import { useQuery } from '@tanstack/react-query'
import { Bell } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'

import { insightAlertsQuery } from './api'

// Pages show the button at once, and load the forms when somebody presses it.
const ManageAlerts = lazy(async () => ({ default: (await import('./manage-alerts')).ManageAlerts }))
const SourceAlerts = lazy(async () => ({ default: (await import('./source-alerts')).SourceAlerts }))

export type AlertSource = 'errors' | 'logs' | 'surveys'

export type AlertButtonProps = (
  | { insightId: number }
  | {
      source: AlertSource
      /**
       * What it is about. Errors: nothing for all, or `{ fingerprint }` of one. Surveys: `{ survey: id }`. Logs: the
       * filter of the list, as `logs/alert_query/` takes it.
       */
      filter?: object
    }
) & {
  /** Draws something else that opens it, such as an entry of a menu or of the panel at the right. */
  render?: ((open: () => void, count: number | undefined) => ReactNode) | undefined
  size?: 'sm' | 'md' | undefined
}

/** Opens the alerts of an insight, or those on errors, logs or answers of surveys. */
export function AlertButton(props: AlertButtonProps) {
  const [open, setOpen] = useState(false)
  const show = () => setOpen(true)
  const close = () => setOpen(false)
  return (
    <>
      {'insightId' in props ? (
        <InsightTrigger {...props} show={show} />
      ) : (
        (props.render?.(show, undefined) ?? <Trigger size={props.size} show={show} count={undefined} />)
      )}
      <Suspense>
        {open && ('insightId' in props ? <ManageAlerts insightId={props.insightId} onClose={close} /> : <SourceAlerts {...props} onClose={close} />)}
      </Suspense>
    </>
  )
}

function InsightTrigger({ insightId, render, size, show }: { insightId: number; show: () => void } & Pick<AlertButtonProps, 'render' | 'size'>) {
  // Without an answer there is no number, as it only says more.
  const { data } = useQuery(insightAlertsQuery(useTeamId(), insightId))
  const count = data?.length
  return render?.(show, count) ?? <Trigger size={size} show={show} count={count} />
}

function Trigger({ size = 'md', show, count }: { size?: 'sm' | 'md' | undefined; show: () => void; count: number | undefined }) {
  return (
    <Button size={size} icon={<Bell size={14} aria-hidden />} onClick={show}>
      Alerts
      {count !== undefined && count > 0 && (
        <span className="rounded-sm bg-sunken px-1 text-xs text-muted tabular-nums">{count}</span>
      )}
    </Button>
  )
}
