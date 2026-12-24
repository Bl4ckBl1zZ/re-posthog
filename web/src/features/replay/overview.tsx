import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ChevronDown, ChevronRight, ChevronUp, CircleUser, ListFilter, Pin, Plus, X } from 'lucide-react'
import { type ReactNode, useMemo, useRef, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { Tabs } from '@/components/tabs'
import { TaxonomicPicker } from '@/components/taxonomic-picker'
import { TimeAgo } from '@/components/time'
import { WithIcon } from '@/components/value-icon'
import { PersonName } from '@/features/persons/person-card'
import { formatDateTime, formatNumber, plural } from '@/lib/format'
import { propertyLabel } from '@/lib/labels'

import { personQuery, type Recording, type SessionProperties } from './api'
import { Facts } from './device'
import type { Filters } from './filters'
import { formatClock, shortUrl } from './format'
import { fieldsOf, type Item, TYPE } from './player/events'
import { BEFORE } from './player/timeline'
import { setPreferences, toggled, usePreferences } from './preferences'
import { AddToCollection } from './recording-actions'
import type { Remark } from './remarks'
import { useWidth } from './use-width'

/** From here on, the three parts stand side by side. */
const WIDE = 960
/** When the end of a recording is near, it is said. */
const SOON = 10 * 86_400_000

export interface OverviewProps {
  recording: Recording
  properties: SessionProperties | undefined
  /** What the player has loaded, for the settings of the recorder. */
  items: readonly Item[]
  remarks: readonly Remark[]
  onSeek: (time: number) => void
  /** Adds to the filters of the list. Without a list, it opens one. */
  onFilter?: ((change: Partial<Filters>) => void) | undefined
}

/** Whose session it is and what is known about it, below the player. */
export function Overview(props: OverviewProps) {
  const { recording, properties, remarks, onSeek, onFilter } = props
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const { isPanelOpen: isOpen } = usePreferences()
  const filter = onFilter ?? ((change: Partial<Filters>) => void navigate({ to: '/project/$teamId/replay', params: { teamId: team.id }, search: change }))
  const whose = recording.person_id === null ? { distinct_id: recording.distinct_id } : { person: recording.person_id }
  return (
    <section aria-label="About this recording" className="flex min-h-0 shrink-0 flex-col border-t border-line bg-surface" style={isOpen ? { maxHeight: '50%' } : undefined}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2">
        <CircleUser size={16} className="shrink-0 text-muted" aria-hidden />
        <span className="min-w-0 truncate font-medium">
          <PersonName
            person={{
              ...(recording.person_id !== null && { id: recording.person_id }),
              distinctId: recording.distinct_id,
              ...(recording.person_name && { properties: { name: recording.person_name } }),
            }}
          />
        </span>
        <button
          type="button"
          onClick={() => filter({ ...whose, from: 'all' })}
          className="inline-flex items-center rounded-sm text-xs text-muted hover:text-text"
        >
          More from this person <ChevronRight size={12} aria-hidden />
        </button>
        <span className="text-xs text-muted tabular-nums">{formatClock(recording.recording_duration)}</span>
        <span className="text-xs text-muted">
          <TimeAgo value={recording.start_time} />
        </span>
        <Facts properties={properties} recording={recording} onFilter={(key, value) => filter({ properties: [{ type: 'event', key, operator: 'exact', value: [value] }] })} />
        <span className="flex-1" />
        <AddToCollection sessionId={recording.id} />
        <Button
          size="sm"
          variant="ghost"
          aria-expanded={isOpen}
          icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronUp size={14} aria-hidden />}
          onClick={() => setPreferences({ isPanelOpen: !isOpen })}
        >
          {isOpen ? 'Collapse' : 'Expand'}
        </Button>
      </div>
      {isOpen && (
        <div className="flex min-h-0 flex-col gap-4 overflow-y-auto border-t border-line p-3">
          <Parts {...props} filter={filter} />
          <Remarks remarks={remarks} start={Date.parse(recording.start_time)} onSeek={onSeek} />
        </div>
      )}
    </section>
  )
}

type Filter = (change: Partial<Filters>) => void
type PartsProps = OverviewProps & { filter: Filter }

function Parts(props: PartsProps) {
  const box = useRef<HTMLDivElement>(null)
  const width = useWidth(box)
  const { overviewTab } = usePreferences()
  const parts = [
    { value: 'session', label: 'Session', content: <Session {...props} /> },
    { value: 'person', label: 'Person', content: <Person {...props} /> },
    { value: 'device', label: 'Device', content: <Device {...props} /> },
  ] as const
  return (
    <div ref={box}>
      {width >= WIDE ? (
        <div className="grid grid-cols-3 gap-6">
          {parts.map(({ value, label, content }) => (
            <section key={value} aria-label={label} className="min-w-0">
              <h2 className="mb-2 font-semibold">{label}</h2>
              {content}
            </section>
          ))}
        </div>
      ) : (
        <Tabs<(typeof parts)[number]['value']> label="About this recording" tabs={parts} value={overviewTab} onChange={(next) => setPreferences({ overviewTab: next })} />
      )}
    </div>
  )
}

interface Row {
  name: string
  value: ReactNode
  /** What a click on the button filters the list by. */
  by?: Partial<Filters> | undefined
  onUnpin?: () => void
}

function Rows({ rows, filter }: { rows: readonly Row[]; filter: Filter }) {
  return (
    <dl className="flex flex-col">
      {rows.map(({ name, value, by, onUnpin }) => (
        <div key={name} className="group flex min-h-7 items-center gap-2 border-b border-line/60 last:border-b-0">
          <dt className="w-32 shrink-0 truncate text-muted" title={name}>
            {name}
          </dt>
          <dd className="flex min-w-0 flex-1 items-center gap-2">
            <span className="min-w-0 flex-1 wrap-anywhere">{value}</span>
            {by && <IconButton size="sm" label={`Filter by ${name}`} icon={<ListFilter size={12} aria-hidden />} onClick={() => filter(by)} />}
            {onUnpin && <IconButton size="sm" label={`Take ${name} away`} icon={<X size={12} aria-hidden />} onClick={onUnpin} />}
          </dd>
        </div>
      ))}
    </dl>
  )
}

const ofEvent = (key: string, value: string | number | boolean): Partial<Filters> => ({ properties: [{ type: 'event', key, operator: 'exact', value: [value] }] })

/** Rows for those that are known. */
const known = (properties: SessionProperties | undefined, names: readonly string[]): Row[] =>
  names.flatMap((name) => {
    const value = properties?.[name]
    return value === undefined || value === '' ? [] : [{ name: propertyLabel(name, 'event'), value: <WithIcon property={name} value={value}>{String(value)}</WithIcon>, by: ofEvent(name, value) }]
  })

function Session({ recording, properties, items, filter }: PartsProps) {
  const { team } = useCurrentProject()
  const left = Date.parse(recording.expires_at) - Date.now()
  const stats = [
    ['Duration', formatClock(recording.recording_duration)],
    ['Active', formatClock(recording.active_seconds)],
    ['Clicks', formatNumber(recording.click_count)],
    ['Keys', formatNumber(recording.keypress_count)],
    ['Errors', formatNumber(recording.console_error_count)],
    ...(recording.activity_score === undefined ? [] : [['Activity', `${Math.round(recording.activity_score)} %`]]),
  ] as const
  const viewers = recording.viewers ?? []
  return (
    <div className="flex flex-col gap-3">
      {left > 0 && left < SOON && (
        <Banner tone="warning">{`It is deleted in ${plural(Math.max(1, Math.ceil(left / 86_400_000)), 'day')}. In a collection, it stays.`}</Banner>
      )}
      <dl className="flex flex-wrap gap-x-5 gap-y-2">
        {stats.map(([name, value]) => (
          <div key={name}>
            <dt className="text-xs text-muted">{name}</dt>
            <dd className="font-semibold tabular-nums">{value}</dd>
          </div>
        ))}
      </dl>
      <Rows
        filter={filter}
        rows={[
          { name: 'Start', value: formatDateTime(recording.start_time, team.timezone) },
          {
            name: 'First page',
            value: recording.start_url === null ? '–' : <span title={recording.start_url}>{shortUrl(recording.start_url)}</span>,
            by: recording.start_url === null ? undefined : { url: recording.start_url },
          },
          ...known(properties, ['$referring_domain', 'utm_source', 'utm_medium', 'utm_campaign', 'utm_term', 'utm_content', '$lib', '$lib_version']),
          {
            name: 'Session ID',
            value: (
              <span className="flex items-center gap-1">
                <span className="min-w-0 truncate font-mono text-xs">{recording.id}</span>
                <CopyButton text={recording.id} label="Copy session ID" />
              </span>
            ),
          },
          ...(viewers.length > 0 ? [{ name: 'Also watched by', value: viewers.join(', ') }] : []),
        ]}
      />
      <RecorderSettings items={items} />
    </div>
  )
}

/** Libraries write into each recording how they were set up. */
function RecorderSettings({ items }: { items: readonly Item[] }) {
  const [isOpen, setIsOpen] = useState(false)
  const settings = useMemo(() => {
    const found: Record<string, unknown> = {}
    for (const { event } of items) {
      if (event.type !== TYPE.Custom) continue
      const { tag, payload } = fieldsOf(event.data)
      if (tag === '$session_options' || tag === '$posthog_config') Object.assign(found, fieldsOf(payload))
    }
    return found
  }, [items])
  if (Object.keys(settings).length === 0) return null
  return (
    <div>
      <Button size="sm" variant="ghost" aria-expanded={isOpen} icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />} onClick={() => setIsOpen(!isOpen)}>
        Settings at the time of the recording
      </Button>
      {isOpen && (
        <div className="[&_pre]:max-h-64">
          <CodeBlock label="Settings at the time of the recording" code={JSON.stringify(settings, null, 2)} />
        </div>
      )}
    </div>
  )
}

function Person({ recording, properties, filter }: PartsProps) {
  const { team } = useCurrentProject()
  const { pinned } = usePreferences()
  const person = useQuery({ ...personQuery(team.id, recording.person_id ?? ''), enabled: recording.person_id !== null })
  const of = person.data?.properties ?? {}
  const ofPerson = (key: string): Row | null => {
    const value = of[key]
    if (value === undefined || value === null || value === '') return null
    const isPlain = typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean'
    const by: Partial<Filters> | undefined = isPlain ? { properties: [{ type: 'person', key, operator: 'exact', value: [value] }] } : undefined
    return { name: propertyLabel(key, 'person'), value: isPlain ? <WithIcon property={key} value={value}>{String(value)}</WithIcon> : JSON.stringify(value), by }
  }
  const usual = ['email', 'name', 'username'].filter((key) => !pinned.includes(key)).flatMap((key) => ofPerson(key) ?? [])
  const { $geoip_country_code: code, $geoip_country_name: country, $geoip_city_name: city } = properties ?? {}
  return (
    <div className="flex flex-col gap-3">
      <Rows
        filter={filter}
        rows={[
          ...usual,
          {
            name: 'Distinct ID',
            value: (
              <span className="flex items-center gap-1">
                <span className="min-w-0 truncate font-mono text-xs">{recording.distinct_id}</span>
                <CopyButton text={recording.distinct_id} label="Copy distinct ID" />
              </span>
            ),
            by: { distinct_id: recording.distinct_id },
          },
          ...(person.data ? [{ name: 'First seen', value: formatDateTime(person.data.created_at, team.timezone) }] : []),
          ...(country === undefined
            ? []
            : [{
                name: 'Place',
                value: (
                  <WithIcon kind="country" value={String(code ?? country)}>
                    {[city, country].filter(Boolean).join(', ')}
                  </WithIcon>
                ),
                by: ofEvent('$geoip_country_name', country),
              }]),
          ...pinned.map((key): Row => ({
            ...(ofPerson(key) ?? { name: propertyLabel(key, 'person'), value: <span className="text-muted">not set</span> }),
            onUnpin: () => setPreferences({ pinned: toggled(pinned, key) }),
          })),
        ]}
      />
      {recording.person_id === null && <p className="text-xs text-muted">There is no profile of this person.</p>}
      <div>
        <TaxonomicPicker
          groups={['person_properties']}
          placeholder="Search person properties"
          onPick={({ value }) => !pinned.includes(String(value)) && setPreferences({ pinned: [...pinned, String(value)] })}
          trigger={
            <Button size="sm" variant="ghost" icon={<Pin size={14} aria-hidden />}>
              Add property <Plus size={12} aria-hidden />
            </Button>
          }
        />
      </div>
    </div>
  )
}

const DEVICE = [
  '$browser',
  '$browser_version',
  '$browser_language',
  '$os',
  '$os_name',
  '$os_version',
  '$device_type',
  '$device_manufacturer',
  '$device_model',
  '$app_name',
  '$app_version',
  '$timezone',
]

function Device({ recording, properties, filter }: PartsProps) {
  const size = (kind: 'screen' | 'viewport') => {
    const [width, height] = [properties?.[`$${kind}_width`], properties?.[`$${kind}_height`]]
    return width === undefined || height === undefined ? [] : [{ name: kind === 'screen' ? 'Screen' : 'Window', value: `${width} × ${height}` }]
  }
  return (
    <Rows
      filter={filter}
      rows={[
        ...known(properties, DEVICE),
        ...size('screen'),
        ...size('viewport'),
        {
          name: 'Recorded in',
          value: recording.snapshot_source === 'mobile' ? 'A mobile app' : 'A browser',
          by: { source: recording.snapshot_source === 'mobile' ? 'mobile' : 'web' },
        },
      ]}
    />
  )
}

function Remarks({ remarks, start, onSeek }: { remarks: readonly Remark[]; start: number; onSeek: (time: number) => void }) {
  return (
    <section aria-label="Comments">
      <h2 className="mb-1 font-semibold">Comments</h2>
      {remarks.length === 0 ? (
        <p className="text-muted">None yet. Press C to write one at this moment, or E for an emoji.</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {remarks.map(({ id, time, text, author, created }) => (
            <li key={id} className="flex items-baseline gap-2">
              {time !== null && (
                <button type="button" onClick={() => onSeek(time - BEFORE)} className="shrink-0 rounded-sm text-accent tabular-nums hover:underline">
                  {formatClock((time - start) / 1000)}
                </button>
              )}
              <p className="min-w-0 wrap-anywhere whitespace-pre-wrap">{text}</p>
              <span className="shrink-0 text-xs text-muted">
                {author} · <TimeAgo value={created} />
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
