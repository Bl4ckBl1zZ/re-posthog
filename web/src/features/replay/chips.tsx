import { Clock, FlaskConical, Globe, Hash, ListFilter, MessageSquare, MousePointerClick, Smartphone, Terminal, User, X, Zap } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { describeFilter, isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { filterIcon } from '@/components/property-filter/filter-icon'
import { Select } from '@/components/select'
import { Checkbox } from '@/components/switch'
import { cx } from '@/lib/cx'
import { eventLabel } from '@/lib/labels'

import { type EventFilter, type Filters, type Level, lengthOf, LEVELS, MAX_PROPERTIES } from './filters'
import { formatClock, shortUrl } from './format'
import { toggled } from './preferences'

export type Change = (change: Partial<Filters>) => void

export interface Chip {
  key: string
  icon: ReactNode
  text: string
  remove: Partial<Filters>
  /** What a click opens. Without it, the filter can only be removed. */
  editor?: (change: Change) => ReactNode
}

const LEVEL_LABELS: Record<Level, string> = { info: 'Info', warn: 'Warnings', error: 'Errors' }
const icon = { size: 12, 'aria-hidden': true } as const

export function describeEventFilter({ event, action, name, properties = [] }: EventFilter): string {
  const what = event !== undefined ? eventLabel(event) : action !== undefined ? (name ?? `Action ${action}`) : 'Any event'
  return properties.length === 0 ? what : `${what} where ${properties.map(describeFilter).join(' and ')}`
}

export function describeLength(filters: Filters): string {
  const { min, max, active } = lengthOf(filters)
  const what = active ? 'Active time' : 'Duration'
  // Filters of PostHog have a thousandth more, for what must be more and not the same.
  const text = (seconds: number) => (seconds < 60 ? `${Math.round(seconds)} s` : formatClock(seconds))
  if (min !== undefined && max !== undefined) return `${what} ${text(min)} to ${text(max)}`
  if (min !== undefined) return `${what} > ${text(min)}`
  return max === undefined ? 'Any length' : `${what} < ${text(max)}`
}

const without = <Item,>(list: readonly Item[], index: number) => (list.length > 1 ? list.toSpliced(index, 1) : undefined)

const atLeast = (name: 'clicks' | 'keys' | 'mouse', least: number | undefined): Partial<Filters> =>
  name === 'clicks' ? { clicks: least } : name === 'keys' ? { keys: least } : { mouse: least }

/** Each filter that is set, besides the dates. */
export function chipsOf(filters: Filters, names: { person?: string | undefined } = {}): Chip[] {
  const { min, max, person, distinct_id, events = [], event_filters = [], properties = [], errors, levels, console, commented, comment, clicks, keys, mouse, source, url } = filters
  const chips: Chip[] = []
  if (min !== undefined || max !== undefined) {
    chips.push({
      key: 'length',
      icon: <Clock {...icon} />,
      text: describeLength(filters),
      remove: { min: undefined, max: undefined, active: undefined },
      editor: (change) => <LengthEditor filters={filters} onChange={change} />,
    })
  }
  if (person !== undefined) chips.push({ key: 'person', icon: <User {...icon} />, text: `Person: ${names.person ?? person}`, remove: { person: undefined } })
  if (distinct_id !== undefined) {
    chips.push({ key: 'distinct_id', icon: <User {...icon} />, text: `Distinct ID: ${distinct_id}`, remove: { distinct_id: undefined } })
  }
  events.forEach((event, index) => {
    chips.push({
      key: `event ${index} ${event}`,
      icon: <Zap {...icon} />,
      text: eventLabel(event),
      remove: { events: without(events, index) },
      editor: (change) => (
        <EventEditor
          filter={{ event }}
          // With a property it is one of the other kind.
          onChange={(next) => change({ events: without(events, index), event_filters: [...event_filters, next] })}
        />
      ),
    })
  })
  event_filters.forEach((filter, index) => {
    chips.push({
      key: `event filter ${index}`,
      icon: filter.action === undefined ? <Zap {...icon} /> : <MousePointerClick {...icon} />,
      text: describeEventFilter(filter),
      remove: { event_filters: without(event_filters, index) },
      editor: (change) => <EventEditor filter={filter} onChange={(next) => change({ event_filters: event_filters.with(index, next) })} />,
    })
  })
  properties.forEach((filter, index) => {
    chips.push({
      key: `property ${index} ${filter.type} ${filter.key}`,
      icon: filterIcon(filter, 12) ?? <ListFilter {...icon} />,
      text: describeFilter(filter),
      remove: { properties: without(properties, index) },
      editor: (change) => (
        <PropertyEditor
          filter={filter}
          onChange={(next) => change({ properties: next === null ? without(properties, index) : properties.with(index, next) })}
        />
      ),
    })
  })
  const shown = levels ?? (errors ? (['error'] as const) : [])
  if (shown.length > 0) {
    chips.push({
      key: 'levels',
      icon: <Terminal {...icon} />,
      text: `Console: ${shown.map((level) => LEVEL_LABELS[level].toLowerCase()).join(' or ')}`,
      remove: { levels: undefined, errors: undefined },
      editor: (change) => (
        <div className="flex flex-col gap-2">
          {LEVELS.map((level) => (
            <Checkbox
              key={level}
              label={LEVEL_LABELS[level]}
              checked={shown.includes(level)}
              onChange={() => {
                const next = toggled(shown, level)
                change({ errors: undefined, levels: next.length > 0 ? next : undefined })
              }}
            />
          ))}
        </div>
      ),
    })
  }
  if (console !== undefined) {
    chips.push({
      key: 'console',
      icon: <Terminal {...icon} />,
      text: `Console contains “${console}”`,
      remove: { console: undefined },
      editor: (change) => <TextEditor label="Text in a console message" value={console} onChange={(next) => change({ console: next })} />,
    })
  }
  if (commented || comment !== undefined) {
    chips.push({
      key: 'comment',
      icon: <MessageSquare {...icon} />,
      text: comment === undefined ? 'Has comments' : `A comment contains “${comment}”`,
      remove: { commented: undefined, comment: undefined },
      editor: (change) => (
        <TextEditor
          label="Text in a comment. Empty for any"
          value={comment ?? ''}
          onChange={(next) => change({ comment: next, commented: next === undefined ? true : undefined })}
        />
      ),
    })
  }
  if (url !== undefined) {
    chips.push({
      key: 'url',
      icon: <Globe {...icon} />,
      text: `First page contains “${shortUrl(url)}”`,
      remove: { url: undefined },
      editor: (change) => <TextEditor label="Part of the first address" value={url} onChange={(next) => change({ url: next })} />,
    })
  }
  for (const [name, value, label] of [
    ['clicks', clicks, 'clicks'],
    ['keys', keys, 'keys'],
    ['mouse', mouse, 'mouse events'],
  ] as const) {
    if (value === undefined) continue
    chips.push({
      key: name,
      icon: <Hash {...icon} />,
      text: `At least ${value} ${label}`,
      remove: atLeast(name, undefined),
      editor: (change) => (
        <TextEditor
          type="number"
          label={`At least so many ${label}`}
          value={String(value)}
          onChange={(next) => {
            const least = next === undefined ? undefined : Math.max(0, Math.round(Number(next)) || 0)
            change(atLeast(name, least))
          }}
        />
      ),
    })
  }
  if (source !== undefined) {
    chips.push({
      key: 'source',
      icon: <Smartphone {...icon} />,
      text: source === 'web' ? 'Recorded in a browser' : 'Recorded in a mobile app',
      remove: { source: undefined },
      editor: (change) => (
        <Select
          aria-label="Recorded in"
          value={source}
          options={[
            { value: 'web', label: 'Browser' },
            { value: 'mobile', label: 'Mobile app' },
          ]}
          onChange={(next) => change({ source: next })}
        />
      ),
    })
  }
  return chips
}

/** The choice for test users is no chip of its own in the form, only in the bar. */
export const testsChip = (remove: Partial<Filters>): Chip => ({ key: 'tests', icon: <FlaskConical {...icon} />, text: 'Without test users', remove })

interface ChipViewProps {
  chip: Chip
  onChange: Change
  isOpen?: boolean
}

/** A filter that is changed with a click on its text, and removed with one on the cross. */
export function ChipView({ chip, onChange, isOpen = false }: ChipViewProps) {
  const [open, setOpen] = useState(isOpen)
  const text = (
    <>
      <span className="shrink-0 text-muted">{chip.icon}</span>
      <span className="truncate">{chip.text}</span>
    </>
  )
  const look = 'flex h-6 min-w-0 items-center gap-1 rounded-l-md pl-1.5 text-xs'
  return (
    <span className="inline-flex max-w-full items-center rounded-md border border-line bg-sunken">
      {chip.editor ? (
        <Popover
          label={chip.text}
          open={open}
          onOpenChange={setOpen}
          trigger={
            <button type="button" title={chip.text} className={cx(look, 'hover:bg-line')}>
              {text}
            </button>
          }
        >
          <div className="w-96 max-w-full p-3">{chip.editor(onChange)}</div>
        </Popover>
      ) : (
        <span title={chip.text} className={look}>
          {text}
        </span>
      )}
      <button
        type="button"
        aria-label={`Remove ${chip.text}`}
        onClick={() => onChange(chip.remove)}
        className="flex size-6 shrink-0 items-center justify-center rounded-r-md text-muted hover:bg-line hover:text-text"
      >
        <X size={12} aria-hidden />
      </button>
    </span>
  )
}

/** Counts once Enter is pressed or the box is left. */
function TextEditor({ label, value, type = 'text', onChange }: { label: string; value: string; type?: 'text' | 'number'; onChange: (value: string | undefined) => void }) {
  const [text, setText] = useState(value)
  const save = () => text.trim() !== value && onChange(text.trim() || undefined)
  return (
    <label className="flex flex-col gap-1">
      <span className="font-medium">{label}</span>
      <Input
        autoFocus
        type={type}
        {...(type === 'number' && { min: 0 })}
        value={text}
        onValueChange={setText}
        onBlur={save}
        onKeyDown={(event) => event.key === 'Enter' && save()}
      />
    </label>
  )
}

/** One property. It counts as soon as nothing is missing in it. Null once it was removed. */
export function PropertyEditor({ filter, onChange }: { filter: PropertyFilter; onChange: (filter: PropertyFilter | null) => void }) {
  const teamId = useTeamId()
  const [draft, setDraft] = useState([filter])
  return (
    <PropertyFilterEditor
      teamId={teamId}
      filters={draft}
      types={['event', 'person', 'session', 'group', 'cohort', 'feature', 'element', 'event_metadata', 'hogql']}
      onChange={(next) => {
        setDraft(next)
        const [first] = next
        if (!first) onChange(null)
        else if (isComplete(first)) onChange(first)
      }}
    />
  )
}

function EventEditor({ filter, onChange }: { filter: EventFilter; onChange: (filter: EventFilter) => void }) {
  const teamId = useTeamId()
  const [draft, setDraft] = useState(filter.properties ?? [])
  const done = draft.filter(isComplete).slice(0, MAX_PROPERTIES)
  const isSame = JSON.stringify(done) === JSON.stringify(filter.properties ?? [])
  const canBeEmpty = filter.event !== undefined || filter.action !== undefined
  return (
    <div className="flex flex-col gap-3">
      <p className="font-medium">{describeEventFilter({ ...filter, properties: undefined })}</p>
      <PropertyFilterEditor teamId={teamId} filters={draft} types={['event', 'person', 'group', 'cohort']} addLabel="Add a property of the event" onChange={setDraft} />
      <div className="flex justify-end">
        <Button
          size="sm"
          disabled={isSame || (done.length === 0 && !canBeEmpty)}
          onClick={() => onChange({ ...filter, properties: done.length > 0 ? done : undefined })}
        >
          Apply
        </Button>
      </div>
    </div>
  )
}

const UNITS = [
  { value: '1', label: 'seconds' },
  { value: '60', label: 'minutes' },
  { value: '3600', label: 'hours' },
] as const

/** Longer or shorter than so much, of the whole time or that of use. */
export function LengthEditor({ filters, onChange }: { filters: Filters; onChange: Change }) {
  const { min, max, active } = lengthOf(filters)
  const isLess = min === undefined && max !== undefined
  const seconds = Math.round((isLess ? max : min) ?? 0)
  const usual = seconds >= 3600 && seconds % 3600 === 0 ? '3600' : seconds >= 60 && seconds % 60 === 0 ? '60' : '1'
  const [unit, setUnit] = useState<(typeof UNITS)[number]['value']>(usual)
  const [text, setText] = useState(String(seconds / Number(usual)))
  const save = (next: { isLess?: boolean; active?: boolean; unit?: string; text?: string }) => {
    const value = Math.max(0, Number(next.text ?? text) || 0) * Number(next.unit ?? unit)
    const isBelow = next.isLess ?? isLess
    onChange({
      // Nothing at all is not the same as the usual length.
      min: isBelow ? undefined : value,
      max: isBelow ? value : undefined,
      active: (next.active ?? active) || undefined,
    })
  }
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Select
        inline
        aria-label="Kind of length"
        value={active ? 'active' : 'all'}
        options={[
          { value: 'active', label: 'Active time' },
          { value: 'all', label: 'Whole time' },
        ]}
        onChange={(next) => save({ active: next === 'active' })}
      />
      <Select
        inline
        aria-label="Longer or shorter"
        value={isLess ? 'less' : 'more'}
        options={[
          { value: 'more', label: '>' },
          { value: 'less', label: '<' },
        ]}
        onChange={(next) => save({ isLess: next === 'less' })}
      />
      <span className="w-20">
        <Input
          type="number"
          min={0}
          aria-label="Length"
          value={text}
          onValueChange={setText}
          onBlur={() => save({})}
          onKeyDown={(event) => event.key === 'Enter' && save({})}
        />
      </span>
      <Select
        inline
        aria-label="Unit"
        value={unit}
        options={UNITS}
        onChange={(next) => {
          setUnit(next)
          save({ unit: next })
        }}
      />
    </div>
  )
}
