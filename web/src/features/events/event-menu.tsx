import type { QueryClient } from '@tanstack/react-query'
import { Bug, ChartNoAxesColumn, Link2, MousePointerClick, Sparkles } from 'lucide-react'

import { toast } from '@/components/toast'
import type { MenuEntry } from '@/components/menu'
import { type ActionStep, AUTOCAPTURE, createAction } from '@/features/actions/api'
import { newInsightLink } from '@/features/insights/links'
import { copyText } from '@/lib/clipboard'
import { eventLabel } from '@/lib/labels'

import { type EventKey, fullEventQuery, type FullEvent, toKey } from './explore'

export interface EventLinks extends EventKey {
  name: string
  issueId?: string | undefined
  traceId?: string | undefined
}

/** The address that opens the explorer with the details of one event. */
export const eventAddress = (teamId: number, event: EventKey) =>
  `/project/${teamId}/activity/explore?open=${encodeURIComponent(toKey(event))}`

export async function copyEventLink(teamId: number, event: EventKey, note?: string) {
  try {
    await copyText(new URL(eventAddress(teamId, event), window.location.origin).href)
    toast.success('Copied link to event', note)
  } catch {
    toast.error('Could not copy', 'The browser did not allow it.')
  }
}

interface MenuOptions {
  teamId: number
  client: QueryClient
  /** Goes to another page. */
  go: (href: string) => void
}

/** What can be done with an event of a list. */
export function eventMenu(event: EventLinks, { teamId, client, go }: MenuOptions): MenuEntry[] {
  const make = async () => {
    try {
      const full = await client.fetchQuery(fullEventQuery(teamId, event))
      if (!full) throw new Error('The event was not found.')
      const action = await createAction(teamId, actionOf(full.event))
      await client.invalidateQueries({ queryKey: ['actions', teamId] })
      toast.success('Action created')
      go(`/project/${teamId}/actions/${action.id}`)
    } catch (error) {
      toast.error('Could not create the action', error instanceof Error ? error.message : undefined)
    }
  }
  const series = { kind: 'EventsNode', event: event.name, name: event.name }
  return [
    { label: 'Create action from event', icon: <MousePointerClick size={14} aria-hidden />, onSelect: () => void make() },
    { label: 'Copy link to event', icon: <Link2 size={14} aria-hidden />, onSelect: () => void copyEventLink(teamId, event) },
    event.issueId !== undefined && {
      label: 'Visit issue',
      icon: <Bug size={14} aria-hidden />,
      href: `/project/${teamId}/error_tracking/${encodeURIComponent(event.issueId)}`,
    },
    event.traceId !== undefined && {
      label: 'View LLM trace',
      icon: <Sparkles size={14} aria-hidden />,
      href: `/project/${teamId}/ai/traces/${encodeURIComponent(event.traceId)}`,
    },
    {
      label: 'Try out in Insights',
      icon: <ChartNoAxesColumn size={14} aria-hidden />,
      href: newInsightLink(teamId, { kind: 'TrendsQuery', series: [series] }),
    },
  ]
}

const textOf = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

/** The action that finds events like this one: the same page, or the same element. */
export function actionOf(event: Pick<FullEvent, 'event' | 'properties' | 'elements_chain'>): { name: string; steps: ActionStep[] } {
  const url = textOf(event.properties.$current_url)
  if (event.event === '$pageview' && url !== undefined) {
    const path = URL.canParse(url) ? new URL(url).pathname : url
    return { name: `Pageview on ${path}`, steps: [{ event: '$pageview', url, url_matching: 'exact' }] }
  }
  if (event.event === AUTOCAPTURE) {
    const [first = ''] = event.elements_chain.split(/;(?=[a-z])/)
    const read = (name: string) => new RegExp(`(?:^|[:"])${name}="((?:\\\\.|[^"\\\\])*)"`).exec(first)?.[1]?.replace(/\\(.)/g, '$1')
    const tag = /^[\w-]+/.exec(first)?.[0]
    const text = read('text')
    const href = read('href') ?? read('attr__href')
    const step: ActionStep = {
      event: AUTOCAPTURE,
      ...(tag !== undefined && { tag_name: tag }),
      ...(text && { text, text_matching: 'exact' as const }),
      ...(href && { href, href_matching: 'exact' as const }),
      ...(url !== undefined && { url, url_matching: 'exact' as const }),
    }
    return { name: `Interaction with ${tag ?? 'element'}${text ? ` "${text}"` : ''}`, steps: [step] }
  }
  return { name: `${eventLabel(event.event)} event`, steps: [{ event: event.event }] }
}
