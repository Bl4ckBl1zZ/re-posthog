import { Link, useParams } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { Sparkline } from '@/charts'

import { toLabel } from './chart-data'

type Tag = { name: string; attributes: Map<string, unknown> }

export const isTag = (value: unknown) => toTag(value) !== null

/** What the server makes of `<a href="...">` in SQL: `['__hx_tag', 'a', 'href', '...']`. */
function toTag(value: unknown): Tag | null {
  if (!Array.isArray(value) || value[0] !== '__hx_tag' || typeof value[1] !== 'string') return null
  const rest = value.slice(2) as unknown[]
  const attributes = new Map<string, unknown>()
  for (let index = 0; index + 1 < rest.length; index += 2) attributes.set(String(rest[index]), rest[index + 1])
  return { name: value[1], attributes }
}

/** Anyone can send events, and their values end up in links: only pages of the web are opened. */
function toHref(value: unknown): string | null {
  if (typeof value !== 'string' || !URL.canParse(value)) return null
  return ['http:', 'https:', 'mailto:'].includes(new URL(value).protocol) ? value : null
}

function RecordingLink({ sessionId }: { sessionId: string }) {
  // Shared dashboards are in no project.
  const { teamId } = useParams({ strict: false })
  if (teamId === undefined) return <span>{sessionId}</span>
  return (
    <Link to="/project/$teamId/replay/$sessionId" params={{ teamId, sessionId }} className="text-accent hover:underline">
      Watch recording
    </Link>
  )
}

/** One value of a result. Tags are drawn, and everything else is text. */
export function SqlCell({ value }: { value: unknown }): ReactNode {
  if (value === null || value === undefined) return <span className="text-muted">null</span>
  const tag = toTag(value)
  if (!tag) return <span>{toLabel(value)}</span>
  const { name, attributes } = tag
  const children = attributes.get('children')
  const inner =
    Array.isArray(children) && !toTag(children)
      ? children.map((child: unknown, index) => <SqlCell key={index} value={index > 0 && typeof child === 'string' ? ` ${child}` : child} />)
      : children !== undefined && <SqlCell value={children} />
  const session = attributes.get('sessionId')
  if (name === 'RecordingButton' && typeof session === 'string') return <RecordingLink sessionId={session} />
  const data = attributes.get('data')
  if (name === 'Sparkline' && Array.isArray(data)) {
    return <Sparkline title="Values" data={data.map((item) => (Number.isFinite(Number(item)) ? Number(item) : null))} />
  }
  const href = toHref(attributes.get('href'))
  if (name === 'a' && href !== null) {
    return (
      <a href={href} target="_blank" rel="noreferrer" className="text-accent hover:underline">
        {inner || href}
      </a>
    )
  }
  if (name === 'strong' || name === 'b') return <strong>{inner}</strong>
  if (name === 'em' || name === 'i') return <em>{inner}</em>
  return <span>{inner}</span>
}
