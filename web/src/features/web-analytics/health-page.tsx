import { Activity, ChartLine, Check as CheckIcon, ChevronDown, RefreshCw, Settings, TriangleAlert } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { AppLink } from '@/components/app-link'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ErrorState, Skeleton } from '@/components/states'
import { cx } from '@/lib/cx'

import { type Check, type HealthCategory, useHealth } from './health'

const SECTIONS: { id: HealthCategory; title: string; about: string; icon: ReactNode }[] = [
  { id: 'events', title: 'Event tracking', about: 'Events that your sites send', icon: <Activity size={20} aria-hidden /> },
  { id: 'configuration', title: 'Configuration', about: 'Settings that decide how good the numbers are', icon: <Settings size={20} aria-hidden /> },
  { id: 'performance', title: 'Performance', about: 'Whether the speed of pages is measured', icon: <ChartLine size={20} aria-hidden /> },
]

const isPassed = ({ status }: Check) => status === 'success'

function StatusIcon({ status, isUrgent }: Check) {
  const box = 'flex size-6 shrink-0 items-center justify-center rounded-full'
  if (status === 'loading') return <Skeleton className="size-6 rounded-full" />
  if (status === 'success') {
    return (
      <span className={cx(box, 'bg-success-soft text-success')}>
        <CheckIcon size={16} aria-hidden />
        <span className="sr-only">Passed:</span>
      </span>
    )
  }
  if (isUrgent) {
    return (
      <span className={cx(box, 'bg-danger-soft text-xs font-bold text-danger')}>
        <span aria-hidden>!</span>
        <span className="sr-only">Urgent:</span>
      </span>
    )
  }
  return (
    <span className={cx(box, 'bg-warning-soft text-warning')}>
      <TriangleAlert size={16} aria-hidden />
      <span className="sr-only">Not passed:</span>
    </span>
  )
}

function CheckItem({ check }: { check: Check }) {
  const { title, text, action, status } = check
  return (
    <li className="flex items-start gap-3 rounded-md border border-line bg-surface p-3">
      <StatusIcon {...check} />
      <div className="min-w-0 flex-1">
        {title.startsWith('$') ? <code className="rounded-sm bg-sunken px-1.5 py-0.5 font-medium">{title}</code> : <span className="font-medium">{title}</span>}
        <div className="mt-0.5 text-muted">{status === 'loading' ? <Skeleton className="h-4 w-32" /> : text}</div>
      </div>
      {action && (
        <AppLink
          href={action.href}
          className="inline-flex h-7 shrink-0 items-center rounded-md border border-control bg-surface px-2 text-xs font-medium whitespace-nowrap hover:bg-sunken"
        >
          {action.label}
        </AppLink>
      )}
    </li>
  )
}

function Section({ title, about, icon, checks }: Omit<(typeof SECTIONS)[number], 'id'> & { checks: Check[] }) {
  // Until somebody presses it, it is open if there is something to do.
  const [chosen, setChosen] = useState<boolean | null>(null)
  const passed = checks.filter(isPassed).length
  const isOpen = chosen ?? passed < checks.length
  return (
    <section aria-label={title} className="rounded-md border border-line bg-surface">
      <h2>
        <button type="button" aria-expanded={isOpen} onClick={() => setChosen(!isOpen)} className="flex w-full items-center gap-3 px-4 py-3 text-left hover:bg-sunken">
          <span className="text-muted">{icon}</span>
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="font-medium">{title}</span>
            <span className="text-xs text-muted">{about}</span>
          </span>
          <Badge tone={passed < checks.length ? 'warning' : 'success'}>
            {passed}/{checks.length} passed
          </Badge>
          <ChevronDown size={16} aria-hidden className={cx('text-muted transition-transform', isOpen && 'rotate-180')} />
        </button>
      </h2>
      {isOpen && (
        <ul className="flex flex-col gap-2 border-t border-line p-4">
          {checks.map((check) => (
            <CheckItem key={check.id} check={check} />
          ))}
        </ul>
      )}
    </section>
  )
}

export function HealthPage() {
  const { checks, error, isRunning, refresh, hasUrgent } = useHealth()
  if (error) return <ErrorState error={error} onRetry={refresh} />
  const isLoading = checks.some(({ status }) => status === 'loading')
  const passed = checks.filter(isPassed).length
  const isGood = passed === checks.length
  return (
    <div className="mt-4 flex max-w-4xl flex-col gap-4">
      {isLoading ? (
        <div className="flex flex-col gap-2 rounded-md border border-line bg-surface p-4">
          <Skeleton className="h-6 w-64" />
          <Skeleton className="h-4 w-48" />
        </div>
      ) : (
        <Banner tone={isGood ? 'success' : hasUrgent ? 'danger' : 'warning'}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <p className="font-semibold">
                {isGood ? 'Everything is set up' : hasUrgent ? 'Some things need your attention' : 'Some things could be better'}
              </p>
              <p>
                {passed} of {checks.length} checks passed
              </p>
            </div>
            <Button size="sm" icon={<RefreshCw size={14} aria-hidden />} loading={isRunning} onClick={refresh}>
              Refresh
            </Button>
          </div>
        </Banner>
      )}
      <div className="flex flex-col gap-3">
        {SECTIONS.map(({ id, ...section }) => (
          <Section key={id} {...section} checks={checks.filter(({ category }) => category === id)} />
        ))}
      </div>
    </div>
  )
}
