import { CircleAlert } from 'lucide-react'
import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { Button } from './button'

interface EmptyStateProps {
  icon?: ReactNode
  title: string
  /** Set this when the message is the whole page, so the page has a heading. */
  isPage?: boolean
  /** What would be here, and how to get it. */
  children?: ReactNode
  action?: ReactNode
  /** In a dashed frame: for a list in which nothing was made yet, not for a search without results. */
  boxed?: boolean
}

function Title({ isPage, children }: { isPage: boolean; children: string }) {
  const Tag = isPage ? 'h1' : 'p'
  return <Tag className="text-base font-semibold">{children}</Tag>
}

export function EmptyState({ icon, title, isPage = false, children, action, boxed = false }: EmptyStateProps) {
  return (
    <div
      className={cx(
        'flex flex-col items-center gap-2 text-center',
        boxed ? 'mt-2 mb-4 w-full rounded-md border-2 border-dashed border-line p-8' : 'px-6 py-14',
      )}
    >
      {icon && <div className="mb-1 text-muted">{icon}</div>}
      <Title isPage={isPage}>{title}</Title>
      {children && <div className="max-w-md text-muted">{children}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  )
}

interface ErrorStateProps {
  error: Error
  title?: string
  onRetry?: () => void
  isPage?: boolean
}

/** Where data should be, but loading it failed. */
export function ErrorState({ error, title = 'This could not be loaded', onRetry, isPage = false }: ErrorStateProps) {
  return (
    <div role="alert" className="flex flex-col items-center gap-2 px-6 py-14 text-center">
      <CircleAlert size={20} className="mb-1 text-danger" aria-hidden />
      <Title isPage={isPage}>{title}</Title>
      <p className="max-w-md text-muted">{error.message}</p>
      {onRetry && (
        <div className="mt-2">
          <Button onClick={onRetry}>Try again</Button>
        </div>
      )}
    </div>
  )
}

/** Grey shape in the size of what is loading. */
export function Skeleton({ className }: { className?: string }) {
  return <div aria-hidden className={cx('animate-pulse rounded-sm bg-sunken', className ?? 'h-4 w-full')} />
}

/** Placeholder of a whole page or panel. */
export function LoadingState({ label = 'Loading…' }: { label?: string }) {
  return (
    <div role="status" className="flex flex-col gap-3 p-4">
      <span className="sr-only">{label}</span>
      <Skeleton className="h-6 w-48" />
      <Skeleton className="h-4 w-full max-w-xl" />
      <Skeleton className="h-4 w-full max-w-lg" />
      <Skeleton className="h-40 w-full" />
    </div>
  )
}
