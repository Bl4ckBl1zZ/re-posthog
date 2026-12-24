import { Bot, ChevronDown, ClipboardCopy, Waypoints } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { AppLink } from '@/components/app-link'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { PropertiesTable } from '@/features/persons/properties-table'
import { JsonView } from '@/features/persons/json-view'
import { RecordingPlayer } from '@/features/replay/recording-dialog'
import { useCurrentProject } from '@/app/session'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { formatDateTime } from '@/lib/format'
import { propertyLabel } from '@/lib/labels'
import { stringifySearch } from '@/lib/search'

import type { Exception, IssueEvent } from './api'
import { explainPrompt, fixPrompt } from './prompts'
import { EXCEPTION_TABS, type ExceptionTab } from './routes'
import { readExceptions, StackTrace, stackText } from './stack'
import { Timeline } from './timeline'

const LABELS: Record<ExceptionTab, string> = {
  stack: 'Stack trace',
  properties: 'Properties',
  timeline: 'Timeline',
  recording: 'Recording',
}

interface ExceptionCardProps {
  event: IssueEvent
  tab: ExceptionTab
  onTab: (tab: ExceptionTab) => void
  /** "First" or "Last", if it is one of these. */
  place?: string | undefined
  /** At the left of the tabs, such as the way back to the list on a phone. */
  back?: ReactNode
  /** Shows only exceptions with a recording, for when this one has none. */
  onOnlyRecorded: () => void
}

/** One exception, with everything that is known about it. */
export function ExceptionCard({ event, tab, onTab, place, back, onOnlyRecorded }: ExceptionCardProps) {
  const { team } = useCurrentProject()
  // Set by a click on a time in the timeline.
  const [from, setFrom] = useState<string | undefined>()
  const exceptions = readExceptions(event.properties)
  const fingerprint = event.properties.$exception_fingerprint
  return (
    <section aria-label="Exception" className="flex min-h-0 flex-1 flex-col">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-line px-2">
        {back}
        <div role="tablist" aria-label="Exception" className="flex min-w-0 flex-1 gap-1 overflow-x-auto lg:justify-center">
          {EXCEPTION_TABS.map((one) => (
            <button
              key={one}
              type="button"
              role="tab"
              aria-selected={one === tab}
              onClick={() => {
                setFrom(undefined)
                onTab(one)
              }}
              className="h-7 shrink-0 rounded-md px-2.5 text-xs font-medium text-muted hover:text-text aria-selected:bg-sunken aria-selected:text-text"
            >
              {LABELS[one]}
            </button>
          ))}
        </div>
        <TraceLink event={event} />
        {tab === 'stack' && exceptions.length > 0 && <PromptMenu exceptions={exceptions} />}
      </div>
      <div role="tabpanel" aria-label={LABELS[tab]} className={cx('min-h-0 flex-1', tab === 'recording' ? 'flex flex-col' : 'overflow-y-auto')}>
        {tab === 'stack' && <StackTrace key={event.uuid} exceptions={exceptions} />}
        {tab === 'properties' && <Properties event={event} />}
        {tab === 'timeline' && (
          <Timeline
            key={event.uuid}
            event={event}
            onTime={
              event.has_recording
                ? (at) => {
                    setFrom(at)
                    onTab('recording')
                  }
                : undefined
            }
          />
        )}
        {tab === 'recording' &&
          (event.has_recording && event.session_id ? (
            <RecordingPlayer key={`${event.uuid} ${from ?? ''}`} compact recordingId={event.session_id} at={from ?? event.timestamp} />
          ) : (
            <EmptyState
              title="No recording"
              action={
                <Button size="sm" onClick={onOnlyRecorded}>
                  Show only exceptions with a recording
                </Button>
              }
            >
              {event.session_id
                ? 'This session was not recorded, or its recording has expired or was deleted.'
                : 'This exception came without a session ID, so no recording belongs to it.'}
            </EmptyState>
          ))}
      </div>
      <footer className="flex min-h-8 shrink-0 flex-wrap items-center gap-x-3 border-t border-line px-3 text-xs text-muted">
        {place && <Badge>{place}</Badge>}
        <span className="tabular-nums">{formatDateTime(event.timestamp, team.timezone)}</span>
        <span className="flex-1" />
        {typeof fingerprint === 'string' && (
          <span className="inline-flex items-center">
            Fingerprint
            <CopyButton text={fingerprint} label="Copy fingerprint" />
          </span>
        )}
        <span className="inline-flex items-center">
          Exception ID
          <CopyButton text={event.uuid} label="Copy exception ID" />
        </span>
      </footer>
    </section>
  )
}

/** An id as it is stored: whole bytes of hex. All zeros mean that there was none. */
export function traceIdOf(value: unknown): string | undefined {
  const id = typeof value === 'string' ? value.toLowerCase() : ''
  return /^([\da-f]{2})+$/.test(id) && !/^0+$/.test(id) ? id : undefined
}

/** To the request in which it happened. Only for exceptions that were sent with a trace. */
function TraceLink({ event }: { event: IssueEvent }) {
  const { team } = useCurrentProject()
  const trace = traceIdOf(event.properties.$trace_id)
  if (trace === undefined) return null
  const span = traceIdOf(event.properties.$span_id)
  return (
    <AppLink
      href={`/project/${team.id}/traces${stringifySearch({ trace, span, ts: event.timestamp })}`}
      className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-xs font-medium text-muted hover:bg-sunken hover:text-text"
    >
      <Waypoints size={14} aria-hidden />
      View trace
    </AppLink>
  )
}

/** Text to give to a coding agent. */
function PromptMenu({ exceptions }: { exceptions: readonly Exception[] }) {
  const copy = (text: string, what: string) =>
    void copyText(text).then(
      () => toast.success(`${what} copied`),
      () => toast.error('Could not copy', 'Select the text and copy it by hand.'),
    )
  const url = window.location.href
  return (
    <div className="flex shrink-0">
      <Button size="sm" variant="ghost" icon={<Bot size={14} aria-hidden />} onClick={() => copy(fixPrompt(exceptions, url), 'Prompt')}>
        <span className="max-xl:sr-only">Copy fix prompt</span>
      </Button>
      <Menu
        align="end"
        trigger={
          <Button size="sm" variant="ghost" aria-label="More to copy">
            <ChevronDown size={14} aria-hidden />
          </Button>
        }
      >
        <MenuItem icon={<Bot size={14} aria-hidden />} onSelect={() => copy(fixPrompt(exceptions, url), 'Prompt')}>
          Prompt to fix it
        </MenuItem>
        <MenuItem icon={<Bot size={14} aria-hidden />} onSelect={() => copy(explainPrompt(exceptions, url), 'Prompt')}>
          Prompt to explain it
        </MenuItem>
        <MenuItem icon={<ClipboardCopy size={14} aria-hidden />} onSelect={() => copy(stackText(exceptions), 'Stack trace')}>
          Stack trace
        </MenuItem>
      </Menu>
    </div>
  )
}

const JSON_VIEW = 'errors.json'

function Properties({ event }: { event: IssueEvent }) {
  const [text, setText] = useState('')
  const [asJson, setAsJson] = useState(() => {
    try {
      return localStorage.getItem(JSON_VIEW) === 'true'
    } catch {
      return false
    }
  })
  const wanted = text.trim().toLowerCase()
  // The stack has a tab of its own, and is long.
  const { $exception_list: _, ...all } = event.properties
  const found = Object.fromEntries(
    Object.entries(all).filter(([key]) => [key, propertyLabel(key, 'event')].some((name) => name.toLowerCase().includes(wanted))),
  )
  return (
    <>
      <div className="sticky top-0 z-1 flex flex-wrap items-center justify-between gap-2 border-b border-line bg-surface px-3 py-1.5">
        <div className="w-64 max-w-full">
          <Input type="search" aria-label="Filter properties" placeholder="Filter properties" value={text} onValueChange={setText} />
        </div>
        <Switch
          label="JSON"
          checked={asJson}
          onChange={(next) => {
            setAsJson(next)
            try {
              localStorage.setItem(JSON_VIEW, String(next))
            } catch {
              // It lasts until the page is closed.
            }
          }}
        />
      </div>
      {asJson ? (
        <div className="p-3">
          <JsonView value={found} open />
        </div>
      ) : (
        <PropertiesTable embedded kind="event" event="$exception" label="Properties of the exception" properties={found} />
      )}
    </>
  )
}
