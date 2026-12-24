import type { ReactNode } from 'react'

/** Title and one line of text above each part. */
export function SectionHead({ title, children, actions }: { title: string; children: ReactNode; actions?: ReactNode }) {
  return (
    <div className="mb-4 flex flex-wrap items-end gap-3">
      <div className="min-w-0 flex-1 basis-64">
        <h2 className="text-base font-semibold">{title}</h2>
        <p className="max-w-2xl text-muted">{children}</p>
      </div>
      {actions}
    </div>
  )
}
