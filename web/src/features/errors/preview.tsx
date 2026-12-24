import { useQuery } from '@tanstack/react-query'
import { ChartColumn, Fingerprint, Package, Plus, RotateCcw, Tags, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject, useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Dialog } from '@/components/dialog'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { EmptyState, ErrorState, LoadingState, Skeleton } from '@/components/states'
import { Tooltip } from '@/components/tooltip'
import { WithIcon } from '@/components/value-icon'
import { formatShare, PieChart, slotColor, type TrendResult } from '@/charts'
import { cx } from '@/lib/cx'
import { formatDateTime, formatNumber } from '@/lib/format'

import { breakdownQuery, type IssueDetail, type IssueNumbers, type IssueScope, type ValueCount } from './api'
import { type Bucket, VolumeBars, VolumeEnds } from './parts'

const PARTS = [
  { value: 'time', label: 'Volume', icon: ChartColumn },
  { value: 'properties', label: 'Breakdown', icon: Tags },
  { value: 'fingerprints', label: 'Fingerprints', icon: Fingerprint },
  { value: 'releases', label: 'Releases', icon: Package },
] as const
type Part = (typeof PARTS)[number]['value']

const PROPERTIES: [property: string, title: string][] = [
  ['$browser', 'Browser'],
  ['$device_type', 'Device type'],
  ['$os', 'Operating system'],
  ['$pathname', 'Path'],
  ['$screen_name', 'Screen name'],
  ['$user_id', 'User ID'],
  ['$ip', 'IP address'],
  ['$geoip_country_name', 'Country'],
  ['$geoip_city_name', 'City'],
  ['$current_url', 'Current URL'],
  ['$lib', 'Library'],
]
/** Each is a query of its own. */
const MOST_OWN = 10

export interface PreviewProps {
  issue: IssueDetail
  scope: IssueScope
  numbers: IssueNumbers | undefined
  error: Error | null
  onRetry: () => void
  /** Sets the time. */
  onRange: (from: string, to: string) => void
  /** Null for exceptions without the property. */
  onFilter: (property: string, value: string | null) => void
  /** Takes the last change of time or filters back. Missing if there is none. */
  onUndo?: (() => void) | undefined
}

/** The upper part of the left side: when and where the issue happens. What is clicked here filters the exceptions below. */
export function Preview(props: PreviewProps) {
  const [part, setPart] = useState<Part>('time')
  return (
    <section aria-label="Summary" className="flex max-h-1/2 shrink-0 border-b border-line max-lg:max-h-none">
      <div role="tablist" aria-label="Summary" aria-orientation="vertical" className="flex shrink-0 flex-col gap-1 border-r border-line p-1">
        {PARTS.map(({ value, label, icon: Icon }) => (
          <Tooltip key={value} content={label} side="right">
            <button
              type="button"
              role="tab"
              aria-label={label}
              aria-selected={part === value}
              onClick={() => setPart(value)}
              className="flex size-8 items-center justify-center rounded-md text-muted hover:bg-sunken aria-selected:bg-accent-soft aria-selected:text-accent"
            >
              <Icon size={16} aria-hidden />
            </button>
          </Tooltip>
        ))}
      </div>
      <div role="tabpanel" aria-label={PARTS.find(({ value }) => value === part)?.label} className="flex min-w-0 flex-1 flex-col overflow-y-auto">
        {part === 'time' && <Volume {...props} />}
        {part === 'properties' && <Properties {...props} />}
        {part === 'fingerprints' && <Values {...props} title="Fingerprints" property="$exception_fingerprint" />}
        {part === 'releases' && <Values {...props} title="Releases" property="$app_version" none="No release" />}
      </div>
    </section>
  )
}

function Head({ title, onUndo, children }: { title: string; onUndo?: (() => void) | undefined; children?: ReactNode }) {
  return (
    <div className="sticky top-0 z-1 flex h-10 shrink-0 items-center gap-3 bg-surface px-3">
      <h2 className="text-xs font-semibold">{title}</h2>
      <div className="flex min-w-0 flex-1 items-center justify-end gap-3">{children}</div>
      {onUndo && (
        <Button size="sm" variant="ghost" icon={<RotateCcw size={12} aria-hidden />} onClick={onUndo}>
          Undo filter
        </Button>
      )}
    </div>
  )
}

function Volume({ numbers, error, onRetry, onRange, onUndo }: PreviewProps) {
  const { team } = useCurrentProject()
  const [hovered, setHovered] = useState<Bucket | null>(null)
  const totals = numbers && [
    ['Occurrences', numbers.occurrences],
    ['Sessions', numbers.sessions],
    ['Users', numbers.users],
  ]
  return (
    <>
      <Head title="Volume" onUndo={onUndo}>
        {hovered ? (
          <span className="truncate text-xs tabular-nums">
            <strong>{formatNumber(hovered.value)}</strong> from {formatDateTime(hovered.label, team.timezone)}
          </span>
        ) : (
          totals && (
            <dl className="flex gap-3 text-xs">
              {totals.map(([label, value]) => (
                <div key={label} className="flex gap-1">
                  <dd className="font-semibold tabular-nums">{formatNumber(value as number)}</dd>
                  <dt className="text-muted">{label}</dt>
                </div>
              ))}
            </dl>
          )
        )}
      </Head>
      <div className="px-3 pb-3">
        {numbers ? (
          <VolumeBars buckets={numbers.volume_buckets} timezone={team.timezone} height="h-44" onHover={setHovered} onSelect={onRange}>
            <VolumeEnds buckets={numbers.volume_buckets} timezone={team.timezone} />
          </VolumeBars>
        ) : error ? (
          <ErrorState error={error} onRetry={onRetry} />
        ) : (
          <Skeleton className="h-44 w-full" />
        )}
      </div>
    </>
  )
}

const OWN = 'errors.breakdowns'

function remembered(teamId: number): string[] {
  try {
    const own: unknown = JSON.parse(localStorage.getItem(`${OWN}.${teamId}`) ?? '[]')
    return Array.isArray(own) ? own.filter((name): name is string => typeof name === 'string').slice(0, MOST_OWN) : []
  } catch {
    return []
  }
}

function Properties(props: PreviewProps) {
  const teamId = useTeamId()
  const [own, setOwn] = useState(() => remembered(teamId))
  const [open, setOpen] = useState<[property: string, title: string] | null>(null)
  const change = (next: string[]) => {
    setOwn(next)
    try {
      localStorage.setItem(`${OWN}.${teamId}`, JSON.stringify(next))
    } catch {
      // It lasts until the page is closed.
    }
  }
  return (
    <>
      <Head title="Breakdown" onUndo={props.onUndo} />
      <div className="flex flex-col gap-px pb-4">
        <Divider>Built-in properties</Divider>
        {PROPERTIES.map(([property, title]) => (
          <Row key={property} {...props} property={property} title={title} onOpen={() => setOpen([property, title])} />
        ))}
        <Divider>Custom properties</Divider>
        {own.map((property) => (
          <Row
            key={property}
            {...props}
            property={property}
            title={property}
            onOpen={() => setOpen([property, property])}
            onRemove={() => change(own.filter((other) => other !== property))}
          />
        ))}
        {own.length < MOST_OWN && <AddProperty onAdd={(property) => !own.includes(property) && change([...own, property])} />}
      </div>
      <Dialog open={open !== null} onOpenChange={() => setOpen(null)} size="lg" title={`Property breakdown: ${open?.[1] ?? ''}`}>
        {open && (
          <Details
            issueId={props.issue.id}
            scope={props.scope}
            property={open[0]}
            onPick={(value) => {
              props.onFilter(open[0], value)
              setOpen(null)
            }}
          />
        )}
      </Dialog>
    </>
  )
}

function Divider({ children }: { children: string }) {
  return (
    <div className="flex h-8 items-center gap-3 px-3">
      <span aria-hidden className="h-px flex-1 bg-line" />
      <h3 className="text-xs font-semibold text-muted">{children}</h3>
      <span aria-hidden className="h-px flex-1 bg-line" />
    </div>
  )
}

function AddProperty({ onAdd }: { onAdd: (property: string) => void }) {
  const teamId = useTeamId()
  const [adding, setAdding] = useState(false)
  return (
    <div className="px-3 pt-1">
      {adding ? (
        <KeyPicker
          teamId={teamId}
          types={['event']}
          filter={null}
          defaultOpen
          placeholder="Choose a property"
          onPick={({ key }) => {
            onAdd(key)
            setAdding(false)
          }}
        />
      ) : (
        <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
          Add property
        </Button>
      )}
    </div>
  )
}

const NONE = 'Not set'
/** As many parts have a colour of their own in the bar. The others are together. */
const SHOWN = 3

interface RowProps extends PreviewProps {
  property: string
  title: string
  onOpen: () => void
  onRemove?: () => void
}

/** Name at the left, which opens all values, and one bar with the most frequent ones, which filter by a click. */
function Row({ issue, scope, property, title, onFilter, onOpen, onRemove }: RowProps) {
  const teamId = useTeamId()
  const { data, error, refetch } = useQuery(breakdownQuery(teamId, issue.id, scope, property, SHOWN + 1))
  const hasNone = data !== undefined && data.results.every(({ value }) => value === null)
  const parts = data?.results.slice(0, SHOWN) ?? []
  const rest = (data?.total ?? 0) - parts.reduce((sum, { count }) => sum + count, 0)
  return (
    <div className="grid h-6 grid-cols-[9rem_minmax(0,1fr)] items-center">
      <span className="flex min-w-0 items-center justify-end gap-1 border-r border-line pr-2">
        {onRemove && <IconButton size="sm" label={`Remove ${title}`} icon={<X size={12} aria-hidden />} onClick={onRemove} />}
        <button
          type="button"
          disabled={hasNone}
          onClick={onOpen}
          title={hasNone ? 'No exception has this property' : `All values of ${title}`}
          className="min-w-0 truncate rounded-sm text-right text-xs font-semibold not-disabled:hover:text-accent not-disabled:hover:underline disabled:text-muted"
        >
          {title}
        </button>
      </span>
      <span className="flex h-5 min-w-0 items-stretch gap-px pr-4 pl-2 text-xs">
        {error ? (
          <button type="button" onClick={() => void refetch()} className="text-danger underline">
            Could not be loaded. Try again
          </button>
        ) : !data ? (
          <Skeleton className="h-full w-full" />
        ) : hasNone ? (
          <span className="text-muted">No data</span>
        ) : (
          <>
            {parts.map(({ value, count }, index) => (
              <button
                key={value ?? ''}
                type="button"
                onClick={() => onFilter(property, value)}
                title={`${value ?? NONE}: ${formatShare(count / data.total)}`}
                aria-label={`${title} ${value ?? NONE}, ${formatShare(count / data.total)}. Filter by it`}
                style={{ flexGrow: count, flexBasis: 0, ...(value !== null && { borderColor: slotColor(index) }) }}
                className={cx(
                  'min-w-1 overflow-hidden border-l-3 bg-sunken px-1 text-left hover:bg-accent-soft',
                  value === null && 'border-line text-muted',
                )}
              >
                <span className="block truncate">
                  <WithIcon property={property} value={value}>
                    {value ?? NONE}
                  </WithIcon>
                </span>
              </button>
            ))}
            {rest > 0 && (
              <span
                title={`Others: ${formatShare(rest / data.total)}`}
                style={{ flexGrow: rest, flexBasis: 0 }}
                className="min-w-1 overflow-hidden bg-sunken px-1 text-muted"
              >
                <span className="block truncate">Others</span>
              </span>
            )}
          </>
        )}
      </span>
    </div>
  )
}

interface DetailsProps {
  issueId: string
  scope: IssueScope
  property: string
  onPick: (value: string | null) => void
}

/** All values, as a ring and as a list. */
function Details({ issueId, scope, property, onPick }: DetailsProps) {
  const { data, error, refetch } = useQuery(breakdownQuery(useTeamId(), issueId, scope, property, 100))
  if (error && !data) return <ErrorState error={error} onRetry={() => void refetch()} />
  if (!data) return <LoadingState />
  const rest = data.total - data.results.reduce((sum, { count }) => sum + count, 0)
  const result = ({ value, count }: ValueCount): TrendResult => ({ label: value ?? NONE, breakdown_value: value ?? NONE, data: [], days: [], count })
  return (
    <div className="grid gap-4 sm:grid-cols-[16rem_minmax(0,1fr)]">
      <PieChart
        donut
        legend={false}
        toolbar={false}
        height={220}
        title={`Values of ${property}`}
        results={data.results.map(result)}
        onPointClick={({ resultIndex }) => {
          const picked = data.results[resultIndex]
          if (picked) onPick(picked.value)
        }}
      />
      <ValueList property={property} total={data.total} results={data.results} rest={rest} onPick={onPick} />
    </div>
  )
}

interface ValueListProps {
  property: string
  total: number
  results: readonly ValueCount[]
  rest?: number
  none?: string
  onPick: (value: string | null) => void
}

function ValueList({ property, total, results, rest = 0, none = NONE, onPick }: ValueListProps) {
  return (
    <ul aria-label="Values" className="flex max-h-96 flex-col overflow-y-auto">
      {results.map(({ value, count }) => (
        <li key={value ?? ''} className="flex items-center gap-2 border-b border-line px-1 last:border-b-0">
          <button
            type="button"
            title="Filter by it"
            onClick={() => onPick(value)}
            className={cx('min-w-0 flex-1 rounded-sm py-1 text-left wrap-anywhere hover:text-accent hover:underline', value === null && 'text-muted')}
          >
            <WithIcon property={property} value={value}>
              {value ?? none}
            </WithIcon>
          </button>
          {value !== null && <CopyButton text={value} label={`Copy ${value}`} />}
          <span className="tabular-nums">{formatNumber(count)}</span>
          <span className="w-12 text-right text-xs text-muted tabular-nums">{formatShare(count / Math.max(1, total))}</span>
        </li>
      ))}
      {rest > 0 && (
        <li className="flex gap-2 px-1 py-1 text-muted">
          <span className="flex-1">Others</span>
          <span className="tabular-nums">{formatNumber(rest)}</span>
          <span className="w-12 text-right text-xs tabular-nums">{formatShare(rest / total)}</span>
        </li>
      )}
    </ul>
  )
}

/** One property with all of its values. */
function Values({ issue, scope, title, property, none, onFilter, onUndo }: PreviewProps & { title: string; property: string; none?: string }) {
  const { data, error, refetch } = useQuery(breakdownQuery(useTeamId(), issue.id, scope, property, 100))
  return (
    <>
      <Head title={title} onUndo={onUndo} />
      <div className="px-3 pb-3">
        {data ? (
          data.results.length === 0 ? (
            <EmptyState title="No exceptions in this time" />
          ) : (
            <ValueList property={property} total={data.total} results={data.results} {...(none !== undefined && { none })} onPick={(value) => onFilter(property, value)} />
          )
        ) : error ? (
          <ErrorState error={error} onRetry={() => void refetch()} />
        ) : (
          <LoadingState />
        )}
      </div>
    </>
  )
}
