import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { ErrorBoundary } from './error-boundary'

interface PageHeaderProps {
  title: string
  description?: ReactNode
  /** Buttons at the right, main action last. */
  actions?: ReactNode
  /** Something above the title, such as a link back to the list. */
  back?: ReactNode
}

/** The heading of a page. Also sets the title of the browser tab. */
export function PageHeader({ title, description, actions, back }: PageHeaderProps) {
  return (
    <header className="flex flex-wrap items-end gap-x-4 gap-y-3 pb-4">
      <title>{`${title} · Analytics`}</title>
      <div className="min-w-0 flex-1 basis-64">
        {back && <div className="mb-1 text-xs text-muted">{back}</div>}
        <h1 className="text-xl font-semibold tracking-tight wrap-anywhere">{title}</h1>
        {description && <p className="mt-0.5 max-w-2xl text-muted">{description}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </header>
  )
}

interface PanelProps {
  title?: ReactNode
  description?: ReactNode
  actions?: ReactNode
  children: ReactNode
  /** For tables and charts that go to the edge. */
  flush?: boolean
  id?: string
}

/** A titled box for one topic. A fault in one leaves the others alone. */
export function Panel({ title, description, actions, children, flush = false, id }: PanelProps) {
  const hasHead = title !== undefined || actions !== undefined
  return (
    <section id={id} className="min-w-0 rounded-lg border border-line bg-surface">
      {hasHead && (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-4 py-3">
          <div className="min-w-0 flex-1 basis-48">
            {title !== undefined && <h2 className="text-base font-semibold">{title}</h2>}
            {description !== undefined && <p className="max-w-2xl text-muted">{description}</p>}
          </div>
          {actions}
        </div>
      )}
      {/* A table takes its round corners from what it stands in. */}
      <div className={cx(hasHead ? 'rounded-b-[inherit]' : 'rounded-[inherit]', !flush && 'p-4')}>
        <ErrorBoundary>{children}</ErrorBoundary>
      </div>
    </section>
  )
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="inline-flex h-5 min-w-5 items-center justify-center rounded-sm border border-line px-1 font-sans text-xs text-muted">
      {children}
    </kbd>
  )
}
