import { Ban, RefreshCw } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { describeRun, explainQueryError, type QueryAnswer, type QueryRun } from '@/api/query'
import { cx } from '@/lib/cx'

import { Banner } from './banner'
import { Button } from './button'
import { ErrorBoundary } from './error-boundary'
import { EmptyState, ErrorState, Skeleton } from './states'
import { TimeAgo } from './time'

interface QueryViewProps<Results> {
  run: QueryRun<Results>
  children: (answer: QueryAnswer<Results>) => ReactNode
  /** Shown when `run` was given no query yet. */
  idle?: ReactNode
  /** CSS height of the place, so that nothing jumps when the result arrives. */
  minHeight?: string
  /** Without its age and the button to refresh, for the first of two results in one card. */
  quiet?: boolean
}

/** The result of `useQueryRun` with all that can happen on the way: loading, stopping, faults, its age. */
export function QueryView<Results>({ run, children, idle = null, minHeight = '16rem', quiet = false }: QueryViewProps<Results>) {
  const { data, error, isRunning, isOutdated, isCancelled, cancel, refresh } = run
  const problem = error && explainQueryError(error)
  let content: ReactNode = idle
  if (data && !(problem && isOutdated)) {
    content = (
      <div aria-busy={isRunning} // Without its colours, but as easy to read.
        className={cx('transition-[filter]', isOutdated && 'grayscale')}>
        <ErrorBoundary retryOnChange>{children(data)}</ErrorBoundary>
      </div>
    )
  } else if (problem) {
    content = (
      <ErrorState title={problem.title} error={new Error(problem.detail)} {...(problem.canRetry && { onRetry: refresh })} />
    )
  } else if (isRunning) {
    content = (
      <div className="flex flex-1 flex-col p-4">
        <Skeleton className="w-full flex-1" />
      </div>
    )
  } else if (isCancelled) {
    content = (
      <EmptyState icon={<Ban size={20} aria-hidden />} title="Stopped" action={<Button onClick={refresh}>Run again</Button>}>
        The query was stopped before it was done.
      </EmptyState>
    )
  }
  return (
    <div className="flex flex-col" style={{ minHeight }}>
      {data && problem && !isOutdated && (
        <div className="p-3">
          <Banner tone="warning">
            Could not refresh: {problem.detail}
          </Banner>
        </div>
      )}
      <div className="flex flex-1 flex-col">{content}</div>
      <div className={cx('flex items-center gap-2 px-4 pb-2 text-xs text-muted', quiet ? 'empty:hidden' : 'min-h-9')}>
        {isRunning ? (
          <Running onCancel={cancel} isOutdated={isOutdated} text={describeRun(run)} />
        ) : (
          data &&
          (isOutdated ? (
            isCancelled && (
              <>
                <span role="status">Stopped. This is the result from before.</span>
                <Button size="sm" variant="ghost" onClick={refresh}>
                  Run again
                </Button>
              </>
            )
          ) : quiet ? null : (
            <>
              <span>
                Calculated <TimeAgo value={data.last_refresh} />
              </span>
              <Button size="sm" variant="ghost" icon={<RefreshCw size={12} aria-hidden />} onClick={refresh}>
                Refresh
              </Button>
            </>
          ))
        )}
      </div>
    </div>
  )
}

/** Quick queries show nothing: words that flash up are only noise. */
function Running({ onCancel, isOutdated, text }: { onCancel: () => void; isOutdated: boolean; text: string }) {
  const [seconds, setSeconds] = useState(0)
  useEffect(() => {
    const timer = setInterval(() => setSeconds((count) => count + 1), 1000)
    return () => clearInterval(timer)
  }, [])
  return (
    <>
      <span role="status">{seconds > 0 && (isOutdated ? `${text} This is the result from before.` : text)}</span>
      {seconds > 0 && (
        <>
          <span aria-hidden className="tabular-nums">
            {seconds} s
          </span>
          <Button size="sm" variant="ghost" onClick={onCancel}>
            Stop
          </Button>
        </>
      )}
    </>
  )
}
