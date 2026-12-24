import { ChevronRight } from 'lucide-react'
import type { ReactNode } from 'react'

import { ErrorBoundary } from '@/components/error-boundary'

/** A part of a page that can be folded away. It starts open. */
export function Collapse({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return (
    <details open className="group/part min-w-0 rounded-lg border border-line bg-surface">
      <summary className="flex cursor-pointer list-none items-center gap-2 rounded-lg px-4 py-3 hover:bg-sunken/60 [&::-webkit-details-marker]:hidden">
        <ChevronRight size={16} className="shrink-0 text-muted transition-transform group-open/part:rotate-90" aria-hidden />
        <span className="min-w-0">
          <h2 className="text-base font-semibold">{title}</h2>
          {description !== undefined && <span className="block text-muted">{description}</span>}
        </span>
      </summary>
      <div className="flex flex-col gap-3 border-t border-line p-4">
        <ErrorBoundary>{children}</ErrorBoundary>
      </div>
    </details>
  )
}
