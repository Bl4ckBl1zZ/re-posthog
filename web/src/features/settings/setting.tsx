import { useRouterState } from '@tanstack/react-router'
import { Link2 } from 'lucide-react'
import { type ReactNode, useEffect, useRef } from 'react'

import { ErrorBoundary } from '@/components/error-boundary'
import { PageHeader } from '@/components/page'

import { ALL_SETTINGS } from './sections'

/** The heading of a section with its settings below each other. */
export function SettingsPage({ title, children }: { title: string; children: ReactNode }) {
  return (
    <>
      <PageHeader title={`Settings - ${title}`} />
      <div className="flex flex-col gap-8">{children}</div>
    </>
  )
}

interface SettingProps {
  /** One of `sections.ts`, which has the title. */
  id: string
  description?: ReactNode
  /** Instead of the usual title. */
  title?: string
  children: ReactNode
}

/** One setting: a title with a link to itself, what it does, and its controls. A fault in one leaves the others alone. */
export function Setting({ id, description, title, children }: SettingProps) {
  const heading = useRef<HTMLHeadingElement>(null)
  const hash = useRouterState({ select: (state) => state.location.hash })
  // Settings come from the server, so the browser has looked for the anchor too early.
  useEffect(() => {
    if (hash === id) heading.current?.scrollIntoView()
  }, [hash, id])
  const name = title ?? ALL_SETTINGS.find((setting) => setting.id === id)?.title ?? ''
  return (
    <section aria-labelledby={id} className="min-w-0">
      <div className="group flex items-center gap-1">
        <h2 ref={heading} id={id} className="scroll-mt-20 text-base font-semibold">
          {name}
        </h2>
        <a
          href={`#${id}`}
          aria-label={`Link to ${name}`}
          className="rounded-md p-1.5 text-muted opacity-0 group-hover:opacity-100 hover:bg-sunken hover:text-text focus-visible:opacity-100"
        >
          <Link2 size={14} aria-hidden />
        </a>
      </div>
      {description !== undefined && <div className="mb-4 max-w-160 text-muted">{description}</div>}
      <div className={description === undefined ? 'mt-2' : undefined}>
        <ErrorBoundary>{children}</ErrorBoundary>
      </div>
    </section>
  )
}

/** A frame around a switch, as wide as its text. */
export function Bordered({ children }: { children: ReactNode }) {
  return <div className="w-fit max-w-full rounded-md border border-line bg-surface px-3 py-2">{children}</div>
}
