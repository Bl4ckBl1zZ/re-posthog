import type { ReactNode } from 'react'

import { ErrorBoundary } from '@/components/error-boundary'

interface SectionProps {
  title: string
  description?: ReactNode
  /** Buttons at the right of the title. */
  actions?: ReactNode
  children: ReactNode
}

/** One part of a long page. A fault in one leaves the others alone. */
export function Section({ title, description, actions, children }: SectionProps) {
  return (
    <section aria-label={title} className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-wrap items-end gap-x-4 gap-y-2">
        <div className="min-w-0 flex-1 basis-64">
          <h2 className="text-base font-semibold">{title}</h2>
          {description !== undefined && <p className="max-w-3xl text-muted">{description}</p>}
        </div>
        {actions}
      </div>
      <ErrorBoundary>{children}</ErrorBoundary>
    </section>
  )
}

export const Divider = () => <hr className="my-6 border-line" />

/** The frame around a table that stands by itself. */
export function TableBox({ children }: { children: ReactNode }) {
  return <div className="min-w-0 rounded-lg border border-line bg-surface">{children}</div>
}
