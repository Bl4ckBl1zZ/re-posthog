import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import type { AlertSummary } from './summary'

/** The part of the form that a line of the summary comes from. */
export type SummaryPart = 'monitor' | 'schedule' | 'notify'

/** What the alert does in one line, with a line above and below. */
export function SummaryView({ summary, header, footer, active }: { summary: AlertSummary; header?: ReactNode; footer?: ReactNode; active?: SummaryPart | undefined }) {
  const parts = [
    { part: 'monitor', label: 'Fires when', value: summary.fires },
    { part: 'schedule', label: 'runs', value: summary.runs },
    { part: 'notify', label: 'notifies', value: summary.tells },
  ] as const
  return (
    <div className="flex w-full flex-col gap-2 rounded-md border border-line bg-surface px-3 py-2 text-left">
      {header}
      <dl className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {parts.map(({ part, label, value }, index) => (
          <div key={part} className="flex items-center gap-1.5">
            {index > 0 && (
              <span aria-hidden className="pr-1.5 text-muted">
                ·
              </span>
            )}
            <dt className={active === part ? 'font-semibold' : 'text-muted'}>{label}</dt>
            <dd className={cx('font-medium', active === part && 'underline decoration-dotted underline-offset-4')}>{value}</dd>
          </div>
        ))}
      </dl>
      {footer && <div className="text-xs text-muted">{footer}</div>}
    </div>
  )
}
