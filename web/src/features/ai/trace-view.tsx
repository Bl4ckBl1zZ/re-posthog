import { useQueries, useQuery, useQueryClient, type UseQueryResult } from '@tanstack/react-query'
import { Box, Braces, ChevronDown, ChevronUp, Copy, Download, type LucideIcon, Search, Sparkles, Waypoints, X } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { saveJson } from '@/charts/core/save-rows'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { PersonName } from '@/features/persons/person-card'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { formatDateTime, plural } from '@/lib/format'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { type EventDetail, eventQuery, saidAboutQuery, type TraceDetail, type TraceEvent } from './api'
import { formatCost, formatSeconds, formatTokens } from './format'
import { Conversation, Data, Marked, MessageLook, PartView, roleName } from './message-view'
import { readMessages } from './messages'
import type { Show } from './routes'
import { describeInternal, hasText, type Texts, threadText, toThread, type Turn } from './thread'
import { toTimeline } from './timeline'
import { toTree, type TreeRow } from './tree'

const KINDS: Record<string, { name: string; icon: LucideIcon; look: string }> = {
  $ai_generation: { name: 'Generation', icon: Sparkles, look: 'text-accent' },
  $ai_embedding: { name: 'Embedding', icon: Braces, look: 'text-warning' },
  $ai_span: { name: 'Span', icon: Box, look: 'text-success' },
  $ai_trace: { name: 'Trace', icon: Waypoints, look: 'text-muted' },
}
const kindOf = (event: string) => KINDS[event] ?? { name: event, icon: Box, look: 'text-muted' }
const describe = (row: TraceEvent) => row.name || row.model || kindOf(row.event).name

/** Texts are loaded one step at a time. Of very long traces, only those of the first ones. */
const MOST_TEXTS = 300

/** Not written in place: only the same function is not run again at every key that somebody presses. */
const allTexts = (all: UseQueryResult<EventDetail>[]): { isPending: boolean; error: Error | null; texts: Texts } => ({
  isPending: all.some(({ isLoading }) => isLoading),
  error: all.find(({ error }) => error)?.error ?? null,
  texts: new Map(all.flatMap(({ data }) => (data ? [[data.uuid, data.properties] as const] : []))),
})

/** What was said in all steps, once somebody needs it. */
function useTexts(teamId: number, events: readonly TraceEvent[], enabled: boolean) {
  const wanted = events.slice(0, MOST_TEXTS)
  return useQueries({
    queries: wanted.map(({ uuid }) => ({ ...eventQuery(teamId, uuid), staleTime: 5 * 60_000, enabled })),
    combine: allTexts,
  })
}

interface TraceViewProps {
  teamId: number
  timezone: string
  detail: TraceDetail
  /** The step that is open. */
  event: string | undefined
  onEvent: (uuid: string) => void
  show: Show
  onShow: (show: Show) => void
}

/** A trace with all its steps. The same on its own page and next to a list. */
export function TraceView({ teamId, timezone, detail, event: picked, onEvent, show, onShow }: TraceViewProps) {
  const client = useQueryClient()
  const [text, setText] = useState('')
  const search = useSettled(text.trim())
  const [markdown, setMarkdown] = useState(true)
  const [isExporting, setExporting] = useState(false)

  const root = detail.events.find(({ event }) => event === '$ai_trace')
  const rows = useMemo(() => {
    const below = toTree(detail.events)
    return root ? [{ event: root, depth: 0 }, ...below.map(({ event, depth }) => ({ event, depth: depth + 1 }))] : below
  }, [detail.events, root])
  const steps = useMemo(() => rows.map(({ event }) => event), [rows])
  const first = steps.find(({ event }) => event === '$ai_generation') ?? steps.find(({ event }) => event !== '$ai_trace') ?? root
  const selected = steps.find(({ uuid }) => uuid === picked) ?? first

  const all = useTexts(teamId, steps, search !== '' || show === 'thread')
  const matches = useMemo(
    () => (search === '' ? [] : steps.filter((step) => hasText(step, all.texts.get(step.uuid), search))),
    [search, steps, all.texts],
  )
  const found = useMemo(() => new Set(matches.map(({ uuid }) => uuid)), [matches])
  const at = selected ? matches.indexOf(selected) : -1

  const open = (step: TraceEvent | undefined) => {
    if (step) onEvent(step.uuid)
  }
  const go = (by: number) => {
    const index = selected ? steps.indexOf(selected) : -1
    open(steps[Math.min(steps.length - 1, Math.max(0, index + by))])
  }
  const goToMatch = (by: number) => {
    if (matches.length === 0) return
    if (show !== 'spans') onShow('spans')
    open(matches[at === -1 ? (by > 0 ? 0 : matches.length - 1) : (at + by + matches.length) % matches.length])
  }
  const isTree = show === 'spans' || show === 'timeline'
  useShortcut('j', 'Next step', () => go(1), { enabled: isTree, group: 'Trace' })
  useShortcut('arrowdown', 'Next step', () => go(1), { enabled: isTree, group: 'Trace' })
  useShortcut('k', 'Previous step', () => go(-1), { enabled: isTree, group: 'Trace' })
  useShortcut('arrowup', 'Previous step', () => go(-1), { enabled: isTree, group: 'Trace' })

  /** All that was said. Loads what is not there yet, a few at a time. */
  const everything = async (): Promise<Texts> => {
    const texts = new Map<string, Record<string, unknown>>()
    const wanted = steps.slice(0, MOST_TEXTS)
    for (let start = 0; start < wanted.length; start += 6) {
      const part = await Promise.all(
        wanted.slice(start, start + 6).map(({ uuid }) => client.fetchQuery({ ...eventQuery(teamId, uuid), staleTime: 5 * 60_000 })),
      )
      for (const { uuid, properties } of part) texts.set(uuid, properties)
    }
    return texts
  }
  const take = (run: (texts: Texts) => unknown) => {
    setExporting(true)
    everything()
      .then(run)
      .catch((error: unknown) => toast.error('The trace could not be read', error instanceof Error ? error.message : undefined))
      .finally(() => setExporting(false))
  }
  const asJson = (texts: Texts) => ({ trace: detail.trace, events: steps.map((step) => ({ ...step, properties: texts.get(step.uuid) ?? null })) })
  const copy = (value: string) => copyText(value).then(() => toast.success('Copied'))

  const more = steps.length > MOST_TEXTS && (search !== '' || show === 'thread')
  return (
    <MessageLook value={{ search, markdown }}>
      <div className="@container flex flex-col gap-3">
        <Summary detail={detail} timezone={timezone} />
        {detail.is_cut && <Banner tone="warning">This trace has more events than can be shown. These are the first ones.</Banner>}
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-48 flex-1 basis-56">
            <Input
              aria-label="Search in this trace"
              placeholder="Search in this trace…"
              value={text}
              onValueChange={setText}
              onKeyDown={(event) => {
                if (event.key === 'Enter') {
                  event.preventDefault()
                  goToMatch(event.shiftKey ? -1 : 1)
                } else if (event.key === 'Escape' && text !== '') {
                  event.stopPropagation()
                  setText('')
                }
              }}
            />
            {text === '' && <Search size={14} aria-hidden className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-muted" />}
          </div>
          {search !== '' && (
            <div className="flex items-center gap-1">
              <span role="status" className="text-xs text-muted tabular-nums">
                {all.isPending ? 'Searching…' : matches.length === 0 ? 'No matches' : at === -1 ? plural(matches.length, 'step') : `${at + 1}/${matches.length} steps`}
              </span>
              <IconButton size="sm" label="Previous match" icon={<ChevronUp size={14} aria-hidden />} disabled={matches.length === 0} onClick={() => goToMatch(-1)} />
              <IconButton size="sm" label="Next match" icon={<ChevronDown size={14} aria-hidden />} disabled={matches.length === 0} onClick={() => goToMatch(1)} />
              <IconButton size="sm" label="Clear the search" icon={<X size={14} aria-hidden />} onClick={() => setText('')} />
            </div>
          )}
          <Switch label="Markdown" checked={markdown} onChange={setMarkdown} />
          <Menu
            align="end"
            trigger={
              <Button size="sm" loading={isExporting} icon={<Copy size={14} aria-hidden />}>
                Copy or save
              </Button>
            }
          >
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => void copy(detail.trace.id)}>
              Copy trace ID
            </MenuItem>
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => take((texts) => copy(threadText(toThread(steps, texts))))}>
              Copy the conversation as text
            </MenuItem>
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => take((texts) => copy(JSON.stringify(asJson(texts), null, 2)))}>
              Copy the trace as JSON
            </MenuItem>
            <MenuItem icon={<Download size={14} aria-hidden />} onSelect={() => take((texts) => saveJson(`trace ${detail.trace.id}`, asJson(texts)))}>
              Save the trace as a JSON file
            </MenuItem>
          </Menu>
        </div>
        {more && <Banner>What was said is loaded for the first {MOST_TEXTS} steps only. The others are searched by their names.</Banner>}
        {all.error && <ErrorState error={all.error} />}
        <Tabs
          label="How to show the trace"
          value={show}
          onChange={onShow}
          tabs={[
            {
              value: 'spans',
              label: 'Spans',
              content: (
                <div className="grid items-start gap-3 @3xl:grid-cols-[18rem_minmax(0,1fr)]">
                  <Tree rows={rows} selected={selected} found={search === '' ? null : found} onPick={open} />
                  {selected ? <Step key={selected.uuid} teamId={teamId} timezone={timezone} row={selected} /> : <EmptyState title="This trace has no steps" />}
                </div>
              ),
            },
            {
              value: 'thread',
              label: 'Thread',
              content: (
                <Thread
                  events={steps}
                  texts={all.texts}
                  isPending={all.isPending}
                  onView={(event) => {
                    open(event)
                    onShow('spans')
                  }}
                />
              ),
            },
            {
              value: 'timeline',
              label: 'Timeline',
              content: (
                <div className="flex flex-col gap-3">
                  <TimelineView rows={rows} selected={selected} found={search === '' ? null : found} onPick={open} />
                  {selected && <Step key={selected.uuid} teamId={teamId} timezone={timezone} row={selected} />}
                </div>
              ),
            },
            { value: 'feedback', label: 'Feedback', content: <Feedback teamId={teamId} traceId={detail.trace.id} /> },
          ]}
        />
      </div>
    </MessageLook>
  )
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-baseline gap-1.5">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="tabular-nums wrap-anywhere">{children}</dd>
    </div>
  )
}

function Summary({ detail: { trace }, timezone }: { detail: TraceDetail; timezone: string }) {
  return (
    <dl aria-label="Summary" className="flex flex-wrap items-center gap-x-4 gap-y-1 rounded-md border border-line bg-surface px-3 py-2">
      <Fact label="Person">
        <PersonName person={{ distinctId: trace.distinct_id }} />
      </Fact>
      <Fact label="Time">{formatDateTime(trace.started_at, timezone)}</Fact>
      <Fact label="Latency">{formatSeconds(trace.latency)}</Fact>
      <Fact label="Tokens">
        {formatTokens(trace.input_tokens)} → {formatTokens(trace.output_tokens)} (∑ {formatTokens(trace.input_tokens + trace.output_tokens)})
      </Fact>
      <Fact label="Cost">{formatCost(trace.cost)}</Fact>
      <Fact label="Calls">{trace.generations}</Fact>
      {trace.models.length > 0 && <Fact label={trace.models.length === 1 ? 'Model' : 'Models'}>{trace.models.join(', ')}</Fact>}
      {trace.errors > 0 && <Badge tone="danger">{plural(trace.errors, 'error')}</Badge>}
    </dl>
  )
}

interface PickProps {
  rows: readonly TreeRow[]
  selected: TraceEvent | undefined
  /** `null` without a search. */
  found: ReadonlySet<string> | null
  onPick: (event: TraceEvent) => void
}

/** Keeps the open step in sight, also when keys or the search have moved it. */
function useInSight(isSelected: boolean) {
  const element = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (isSelected) element.current?.scrollIntoView?.({ block: 'nearest' })
  }, [isSelected])
  return element
}

function Tree({ rows, selected, found, onPick }: PickProps) {
  const kinds = [...new Set(rows.map(({ event }) => event.event))]
  return (
    <section aria-label="Tree" className="min-w-0 rounded-lg border border-line bg-surface @3xl:sticky @3xl:top-16">
      <ol aria-label="Steps" className="max-h-[70vh] overflow-y-auto p-1">
        {rows.map((row) => (
          <TreeStep key={row.event.uuid} row={row} isSelected={selected === row.event} isFaded={found !== null && !found.has(row.event.uuid)} onPick={onPick} />
        ))}
      </ol>
      <ul aria-label="Legend" className="flex flex-wrap gap-x-3 gap-y-1 border-t border-line px-3 py-2 text-xs text-muted">
        {kinds.map((kind) => {
          const { name, icon: Icon, look } = kindOf(kind)
          return (
            <li key={kind} className="flex items-center gap-1">
              <Icon size={12} aria-hidden className={look} />
              {name}
            </li>
          )
        })}
      </ul>
    </section>
  )
}

function TreeStep({ row: { event, depth }, isSelected, isFaded, onPick }: { row: TreeRow; isSelected: boolean; isFaded: boolean; onPick: (event: TraceEvent) => void }) {
  const { icon: Icon, look, name } = kindOf(event.event)
  const element = useInSight(isSelected)
  const numbers = [
    event.latency !== null && formatSeconds(event.latency),
    event.input_tokens !== null && `${formatTokens(event.input_tokens)} → ${formatTokens(event.output_tokens)}`,
    event.cost !== null && formatCost(event.cost),
  ].filter(Boolean)
  return (
    <li>
      <button
        ref={element}
        type="button"
        onClick={() => onPick(event)}
        aria-current={isSelected ? 'true' : undefined}
        // Deep ones stay readable.
        style={{ paddingLeft: `${0.5 + Math.min(depth, 12) * 0.75}rem` }}
        className={cx('flex w-full flex-col rounded-sm py-1 pr-2 text-left hover:bg-sunken', isSelected && 'bg-accent-soft', isFaded && 'opacity-40')}
      >
        <span className="flex w-full items-center gap-1.5">
          <Icon size={14} aria-hidden className={cx('shrink-0', look)} />
          <span className="sr-only">{name}</span>
          <span className="min-w-0 flex-1 truncate font-medium">
            <Marked text={describe(event)} />
          </span>
          {event.is_error && <Badge tone="danger">Error</Badge>}
        </span>
        {numbers.length > 0 && <span className="truncate pl-5 text-xs text-muted tabular-nums">{numbers.join(' · ')}</span>}
      </button>
    </li>
  )
}

/** Shown as messages, so not again as JSON. */
const SHOWN = new Set(['$ai_input', '$ai_output', '$ai_output_choices', '$ai_input_state', '$ai_output_state'])

function Step({ teamId, timezone, row }: { teamId: number; timezone: string; row: TraceEvent }) {
  const event = useQuery(eventQuery(teamId, row.uuid))
  const [tab, setTab] = useState<'messages' | 'details' | 'raw'>('messages')
  const properties = event.data?.properties ?? {}
  const facts: [string, ReactNode][] = [
    ['Type', kindOf(row.event).name],
    ['Time', formatDateTime(row.timestamp, timezone)],
    ['Model', [row.model, row.provider].filter(Boolean).join(' · ')],
    ['Cost', row.cost === null ? '' : formatCost(row.cost)],
    ['Tokens', row.input_tokens === null ? '' : `${formatTokens(row.input_tokens)} input, ${formatTokens(row.output_tokens)} output`],
    ['Latency', row.latency === null ? '' : formatSeconds(row.latency)],
  ]
  const input = readMessages(properties.$ai_input, 'user')
  const output = readMessages(properties.$ai_output_choices ?? properties.$ai_output, 'assistant')
  const states = (
    [
      ['Input', properties.$ai_input_state],
      ['Output', properties.$ai_output_state],
    ] as const
  ).filter(([, value]) => value !== undefined && value !== null)
  const rest = Object.fromEntries(Object.entries(properties).filter(([key]) => !SHOWN.has(key)))
  const messages = (
    <div className="flex flex-col gap-4">
      <Conversation title="Input" messages={input} />
      <Conversation title="Output" messages={output} />
      {states.map(([title, value]) => (
        <Data key={title} title={title} value={value} />
      ))}
      {input.length + output.length + states.length === 0 && <p className="text-muted">What was said is not in this event.</p>}
    </div>
  )
  return (
    <section aria-label={describe(row)} className="min-w-0 rounded-lg border border-line bg-surface p-4">
      <h2 className="mb-2 text-base font-semibold wrap-anywhere">{describe(row)}</h2>
      <dl className="mb-3 flex flex-wrap gap-x-4 gap-y-1">
        {facts
          .filter(([, value]) => value !== '')
          .map(([label, value]) => (
            <Fact key={label} label={label}>
              {value}
            </Fact>
          ))}
      </dl>
      {row.is_error && (
        <div className="mb-3">
          <Banner tone="danger">
            <span className="font-mono text-xs whitespace-pre-wrap wrap-anywhere">
              <Marked text={row.error || 'Unknown error'} />
            </span>
          </Banner>
        </div>
      )}
      {event.error && <ErrorState error={event.error} onRetry={() => void event.refetch()} />}
      {event.isPending && <LoadingState />}
      {event.data && (
        <Tabs
          label="What to show of the step"
          value={tab}
          onChange={setTab}
          tabs={[
            { value: 'messages', label: row.event === '$ai_generation' ? 'Conversation' : 'Input and output', content: messages },
            { value: 'details', label: 'Properties', content: <Properties properties={rest} /> },
            {
              value: 'raw',
              label: 'Raw',
              content: (
                <div className="[&_pre]:max-h-[70vh]">
                  <CodeBlock code={JSON.stringify(event.data, null, 2)} label="Event as JSON" />
                </div>
              ),
            },
          ]}
        />
      )}
    </section>
  )
}

function Properties({ properties }: { properties: Record<string, unknown> }) {
  const rows = Object.entries(properties).toSorted(([left], [right]) => left.localeCompare(right))
  if (rows.length === 0) return <p className="text-muted">There are no other properties.</p>
  return (
    <table aria-label="Properties" className="w-full table-fixed text-left">
      <tbody>
        {rows.map(([name, value]) => (
          <tr key={name} className="border-b border-line align-top last:border-b-0">
            <th scope="row" className="w-2/5 py-1 pr-3 font-mono text-xs font-normal text-muted wrap-anywhere">
              {name}
            </th>
            <td className="py-1 font-mono text-xs whitespace-pre-wrap wrap-anywhere">{typeof value === 'string' ? value : JSON.stringify(value, null, 2)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}

interface ThreadProps {
  events: readonly TraceEvent[]
  texts: Texts
  isPending: boolean
  onView: (event: TraceEvent) => void
}

/** The trace as a chat: what people wrote is at the right. */
function Thread({ events, texts, isPending, onView }: ThreadProps) {
  const [showAll, setShowAll] = useState(false)
  const turns = useMemo(() => toThread(events, texts), [events, texts])
  const internal = turns.filter((turn) => turn.isInternal)
  if (isPending && turns.length === 0) return <LoadingState />
  if (turns.length === 0) return <EmptyState title="Nobody said anything in this trace">Only generations have messages. The steps are in the tab “Spans”.</EmptyState>
  const shown = showAll ? turns : turns.filter((turn) => !turn.isInternal)
  return (
    <div className="flex flex-col gap-3">
      {internal.length > 0 && (
        <div>
          <Button size="sm" aria-expanded={showAll} onClick={() => setShowAll(!showAll)}>
            {showAll ? 'Hide' : 'Show'} {plural(internal.length, 'internal message')} ({describeInternal(internal)})
          </Button>
        </div>
      )}
      <ol aria-label="Conversation" className="flex flex-col gap-3">
        {shown.map((turn, index) => (
          <Bubble key={index} turn={turn} onView={() => onView(turn.event)} />
        ))}
      </ol>
      {isPending && <p className="text-muted">Loading the rest…</p>}
    </div>
  )
}

export function Bubble({ turn: { message, event, isInternal }, onView }: { turn: Turn; onView?: () => void }) {
  const isUser = message.role === 'user'
  return (
    <li className={cx('group flex flex-col gap-1', isUser ? 'items-end' : 'items-start')}>
      <div className={cx('max-w-[85%] rounded-lg border border-line px-3 py-2', isUser ? 'bg-accent-soft' : isInternal ? 'border-dashed bg-sunken' : 'bg-surface')}>
        <p className="text-xs font-medium text-muted">{roleName(message.role)}</p>
        {message.parts.map((part, index) => (
          <PartView key={index} part={part} />
        ))}
      </div>
      <p className="flex items-center gap-2 text-xs text-muted">
        {!isUser && [event.model, event.latency !== null && formatSeconds(event.latency)].filter(Boolean).join(' · ')}
        {event.is_error && !isUser && <Badge tone="danger">Error</Badge>}
        {onView && (
          <button type="button" onClick={onView} className="rounded-sm hover:text-text hover:underline">
            View this step
          </button>
        )}
      </p>
    </li>
  )
}

function TimelineView({ rows, selected, found, onPick }: PickProps) {
  const { bars, length, ticks } = useMemo(() => toTimeline(rows), [rows])
  if (bars.length === 0) return <EmptyState title="This trace has no steps" />
  const columns = 'grid grid-cols-[minmax(8rem,14rem)_minmax(0,1fr)] items-center gap-3'
  return (
    <section aria-label="Timeline" className="rounded-lg border border-line bg-surface p-2">
      <div aria-hidden className={cx(columns, 'pb-1 text-xs text-muted')}>
        <span className="pl-2">Step</span>
        <span className="relative h-4">
          {ticks.map((tick, index) => {
            const place = tick / length
            // The last one would stand out of the box.
            return (
              <span key={tick} style={{ left: `${place * 100}%` }} className={cx('absolute whitespace-nowrap tabular-nums', index > 0 && index < ticks.length - 1 && 'max-sm:hidden', place > 0.92 ? '-translate-x-full' : place > 0 && '-translate-x-1/2')}>
                {tick === 0 ? '0' : formatSeconds(tick / 1000)}
              </span>
            )
          })}
        </span>
      </div>
      <ol aria-label="Steps" className="max-h-[50vh] overflow-y-auto">
        {bars.map(({ row, left, width }) => (
          <TimelineStep
            key={row.event.uuid}
            row={row}
            left={left}
            width={width}
            columns={columns}
            isSelected={selected === row.event}
            isFaded={found !== null && !found.has(row.event.uuid)}
            onPick={onPick}
          />
        ))}
      </ol>
    </section>
  )
}

interface TimelineStepProps {
  row: TreeRow
  left: number
  width: number | null
  columns: string
  isSelected: boolean
  isFaded: boolean
  onPick: (event: TraceEvent) => void
}

function TimelineStep({ row: { event, depth }, left, width, columns, isSelected, isFaded, onPick }: TimelineStepProps) {
  const element = useInSight(isSelected)
  const { look, name } = kindOf(event.event)
  const colour = event.is_error ? 'text-danger' : look
  const time = event.latency === null ? '' : formatSeconds(event.latency)
  return (
    <li>
      <button
        ref={element}
        type="button"
        aria-current={isSelected ? 'true' : undefined}
        onClick={() => onPick(event)}
        className={cx(columns, 'w-full rounded-sm py-1 pr-1 text-left hover:bg-sunken', isSelected && 'bg-accent-soft', isFaded && 'opacity-40')}
      >
        <span className="sr-only">{[describe(event), name, time, event.is_error && 'Error'].filter(Boolean).join(', ')}</span>
        <span aria-hidden className="truncate" style={{ paddingLeft: `${0.5 + Math.min(depth, 8) * 0.625}rem` }}>
          {describe(event)}
        </span>
        <span aria-hidden className="relative h-5">
          {width === null ? (
            <span className={cx('absolute top-1/2 size-2 -translate-1/2 rotate-45 bg-current', colour)} style={{ left: `${left * 100}%` }} />
          ) : (
            <span className={cx('absolute inset-y-0.5 min-w-0.5 rounded-sm bg-current opacity-45', colour)} style={{ left: `${left * 100}%`, width: `${width * 100}%` }} />
          )}
          {time && (
            <span className="absolute inset-y-0 flex items-center px-1 text-xs whitespace-nowrap tabular-nums" style={left > 0.6 ? { right: `${(1 - left) * 100}%` } : { left: `${left * 100}%` }}>
              {time}
            </span>
          )}
        </span>
      </button>
    </li>
  )
}

function Feedback({ teamId, traceId }: { teamId: number; traceId: string }) {
  const feedback = useQuery(saidAboutQuery(teamId, traceId, '$ai_feedback'))
  const metrics = useQuery(saidAboutQuery(teamId, traceId, '$ai_metric'))
  const error = feedback.error ?? metrics.error
  if (error) return <ErrorState error={error} />
  if (!feedback.data || !metrics.data) return <LoadingState />
  const groups = [
    { title: 'Feedback', rows: feedback.data.results },
    { title: 'Metrics', rows: metrics.data.results },
  ].filter(({ rows }) => rows.length > 0)
  if (groups.length === 0) {
    return (
      <EmptyState title="No feedback on this trace">
        Send the events <code className="font-mono text-xs">$ai_feedback</code> or <code className="font-mono text-xs">$ai_metric</code> with its id in{' '}
        <code className="font-mono text-xs">$ai_trace_id</code>.
      </EmptyState>
    )
  }
  return (
    <div className="flex flex-col gap-4">
      {groups.map(({ title, rows }) => (
        <section key={title} aria-label={title}>
          <h3 className="mb-1.5 font-semibold">{title}</h3>
          <ul className="flex flex-col gap-2">
            {rows.map((row) => (
              <li key={row.uuid} className="rounded-md border border-line px-3 py-2">
                <p className="whitespace-pre-wrap wrap-anywhere">{row.text || <span className="text-muted">Without a text</span>}</p>
                <p className="flex gap-2 text-xs text-muted">
                  <PersonName person={{ distinctId: row.distinct_id }} /> <TimeAgo value={row.timestamp} />
                </p>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  )
}
