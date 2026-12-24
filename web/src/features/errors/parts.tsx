import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ChevronDown, CircleCheck, CircleDot, CircleOff, Coffee, Gem, Globe, type LucideIcon, Server, Smartphone, SquareCode, UserRound } from 'lucide-react'
import { type PointerEvent, type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import type { Tone } from '@/components/banner'
import { Button } from '@/components/button'
import { Menu, MenuChoice } from '@/components/menu'
import { displayName, LEVELS } from '@/features/auth/api'
import { membersQuery, projectMembersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'
import { formatDateTime, formatNumber } from '@/lib/format'

import { type Assignee, type Numbers, SEVERITIES, type Severity, type Status, STATUSES } from './api'

export const STATUS_LABELS: Record<Status, string> = {
  active: 'Active',
  resolved: 'Resolved',
  suppressed: 'Suppressed',
}
const STATUS_TONES: Partial<Record<Status, Tone>> = { active: 'warning', resolved: 'success' }

export function StatusBadge({ status }: { status: Status }) {
  const tone = STATUS_TONES[status]
  return <Badge {...(tone && { tone })}>{STATUS_LABELS[status]}</Badge>
}

const STATUS_LOOKS: Record<Status, { icon: LucideIcon; color: string }> = {
  active: { icon: CircleDot, color: 'text-warning' },
  resolved: { icon: CircleCheck, color: 'text-success' },
  suppressed: { icon: CircleOff, color: 'text-muted' },
}

function StatusLabel({ status }: { status: Status }) {
  const { icon: Icon, color } = STATUS_LOOKS[status]
  return (
    <span className="inline-flex items-center gap-1.5">
      <Icon size={14} className={color} aria-hidden />
      {STATUS_LABELS[status]}
    </span>
  )
}

export const SEVERITY_LABELS: Record<Severity, string> = {
  critical: 'Critical',
  high: 'High',
  medium: 'Medium',
  low: 'Low',
}
const SEVERITY_TONES: Partial<Record<Severity, Tone>> = { critical: 'danger', high: 'warning' }

export function SeverityBadge({ severity }: { severity: Severity }) {
  const tone = SEVERITY_TONES[severity]
  return <Badge {...(tone && { tone })}>{SEVERITY_LABELS[severity]}</Badge>
}

const Down = () => <ChevronDown size={14} className="text-muted" aria-hidden />

interface ChoiceProps<T> {
  value: T
  onChange: (value: T) => void
  /** Small ones stand in the rows of the list. */
  size?: 'sm' | 'md'
  disabled?: boolean
}

export function StatusMenu({ value, onChange, size = 'sm', disabled = false }: ChoiceProps<Status>) {
  return (
    <Menu
      trigger={
        <Button size={size} disabled={disabled} aria-label={`Status: ${STATUS_LABELS[value]}`}>
          <StatusLabel status={value} />
          <Down />
        </Button>
      }
    >
      <MenuChoice
        label="Status"
        value={value}
        options={STATUSES.map((status) => ({ value: status, label: <StatusLabel status={status} /> }))}
        onChange={(next) => {
          const status = STATUSES.find((one) => one === next)
          if (status && status !== value) onChange(status)
        }}
      />
    </Menu>
  )
}

export function SeverityMenu({ value, onChange, size = 'sm', disabled = false }: ChoiceProps<Severity | null>) {
  return (
    <Menu
      trigger={
        <Button size={size} disabled={disabled} aria-label={`Severity: ${value === null ? 'No severity' : SEVERITY_LABELS[value]}`}>
          {value === null ? <span className="text-muted">No severity</span> : <SeverityBadge severity={value} />}
          <Down />
        </Button>
      }
    >
      <MenuChoice
        label="Severity"
        value={value ?? ''}
        options={[
          { value: '', label: 'None' },
          ...SEVERITIES.map((severity) => ({ value: severity, label: <SeverityBadge severity={severity} /> })),
        ]}
        onChange={(next) => onChange(SEVERITIES.find((severity) => severity === next) ?? null)}
      />
    </Menu>
  )
}

/** Everybody who can be assigned, and names for those who are, also if they cannot see the project any more. */
export function useAssignees() {
  const { organization, project } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id)).data ?? []
  const added = useQuery({ ...projectMembersQuery(project.id), enabled: project.is_private }).data ?? []
  const named = (list: typeof members) => list.map((member) => ({ value: String(member.user_id), label: displayName(member.user) }))
  const options = named(
    members.filter(({ level, user }) => !project.is_private || level >= LEVELS.admin || added.some((one) => one.user.uuid === user.uuid)),
  )
  return {
    options,
    nameOf: (assignee: Assignee | null) =>
      assignee === null
        ? 'Nobody'
        : (named(members).find(({ value }) => value === String(assignee.id))?.label ?? 'Former member'),
  }
}

export const toAssignee = (value: string): Assignee | null =>
  value === '' ? null : { type: 'user', id: Number(value) }

interface AssigneeMenuProps extends ChoiceProps<Assignee | null> {
  /** For several issues at once, where no name fits. */
  label?: string
}

export function AssigneeMenu({ value, label, onChange, size = 'sm', disabled = false }: AssigneeMenuProps) {
  const { options, nameOf } = useAssignees()
  return (
    <Menu
      trigger={
        <Button size={size} disabled={disabled} aria-label={label ?? `Assignee: ${value === null ? 'Unassigned' : nameOf(value)}`}>
          {label ?? (
            <span className={cx('inline-flex max-w-40 items-center gap-1.5', value === null && 'text-muted')}>
              <UserRound size={14} className="shrink-0" aria-hidden />
              <span className="truncate">{value === null ? 'Unassigned' : nameOf(value)}</span>
            </span>
          )}
          <Down />
        </Button>
      }
    >
      <MenuChoice
        label="Assign to"
        // Nothing is marked for several issues at once.
        value={label !== undefined ? '-' : value === null ? '' : String(value.id)}
        options={[{ value: '', label: 'Nobody' }, ...options]}
        onChange={(next) => onChange(toAssignee(next))}
      />
    </Menu>
  )
}

const PAGES = [
  ['Issues', '/project/$teamId/error_tracking'],
  ['Insights', '/project/$teamId/error_tracking/insights'],
  ['Configuration', '/project/$teamId/error_tracking/configuration'],
] as const

/** The three parts of error tracking. They are pages, so each has an address. */
export function ErrorPages() {
  const { team } = useCurrentProject()
  return (
    <nav aria-label="Error tracking" className="mb-4 flex gap-4 overflow-x-auto border-b border-line">
      {PAGES.map(([label, to]) => (
        <Link
          key={to}
          to={to}
          params={{ teamId: team.id }}
          activeOptions={{ exact: true, includeSearch: false }}
          className="-mb-px flex h-9 shrink-0 items-center border-b-2 border-transparent font-medium text-muted outline-offset-[-2px] hover:text-text aria-[current=page]:border-accent aria-[current=page]:text-text"
        >
          {label}
        </Link>
      ))}
    </nav>
  )
}

const RUNTIMES: [fits: RegExp, label: string, icon: LucideIcon][] = [
  [/react-native|flutter|android|ios|swift|kotlin|unity/, 'Mobile app', Smartphone],
  [/^(web|js|posthog-js)/, 'Browser', Globe],
  [/node|edge|php|go|rust|elixir|dotnet|python/, 'Server', Server],
  [/ruby|rails/, 'Ruby', Gem],
  [/java/, 'Java', Coffee],
]

/** Where the code ran, by the name of the library that sent it. */
export function RuntimeIcon({ library }: { library: unknown }) {
  const name = typeof library === 'string' ? library : ''
  const [, label, Icon] = RUNTIMES.find(([fits]) => fits.test(name)) ?? [null, name || 'Unknown library', SquareCode]
  return (
    <span title={name || label} className="inline-flex shrink-0 text-muted">
      <Icon size={14} aria-hidden />
      <span className="sr-only">{label}</span>
    </span>
  )
}

export type Bucket = Numbers['volume_buckets'][number]

interface VolumeBarsProps {
  buckets: readonly Bucket[]
  timezone: string
  /** Of the bars, such as `h-20`. */
  height?: string
  /** The bar under the pointer, or null. */
  onHover?: (bucket: Bucket | null) => void
  /** A click on a bar gives its two ends, and pulling over several the ends of all of them. */
  onSelect?: (from: string, to: string) => void
  /** Below the bars: the two ends of the time. */
  children?: ReactNode
}

/** Exceptions over time. The periods have odd lengths, so this is no time series chart. */
export function VolumeBars({ buckets, timezone, height = 'h-28', onHover, onSelect, children }: VolumeBarsProps) {
  const [drag, setDrag] = useState<{ from: number; to: number } | null>(null)
  const most = Math.max(1, ...buckets.map(({ value }) => value))
  const total = buckets.reduce((sum, { value }) => sum + value, 0)
  const ends = drag && ([Math.min(drag.from, drag.to), Math.max(drag.from, drag.to)] as const)
  const at = (event: PointerEvent<HTMLDivElement>) => {
    const box = event.currentTarget.getBoundingClientRect()
    const place = Math.floor(((event.clientX - box.left) / Math.max(1, box.width)) * buckets.length)
    return Math.min(buckets.length - 1, Math.max(0, place))
  }
  const width = buckets[0] && buckets[1] ? Date.parse(buckets[1].label) - Date.parse(buckets[0].label) : 0
  const finish = () => {
    setDrag(null)
    const first = ends && buckets[ends[0]]
    const last = ends && buckets[ends[1]]
    if (!onSelect || !first || !last || width <= 0) return
    onSelect(new Date(first.label).toISOString(), new Date(Date.parse(last.label) + width).toISOString())
  }
  return (
    <figure>
      <div
        role="img"
        aria-label={`${formatNumber(total)} exceptions, at most ${formatNumber(most)} in one of ${buckets.length} periods`}
        className={cx('flex items-end gap-px border-b border-line', height, onSelect && 'cursor-crosshair touch-pan-y select-none')}
        onPointerLeave={() => onHover?.(null)}
        {...(onSelect && {
          onPointerDown: (event: PointerEvent<HTMLDivElement>) => {
            if (event.button !== 0 || buckets.length === 0) return
            event.currentTarget.setPointerCapture(event.pointerId)
            setDrag({ from: at(event), to: at(event) })
          },
          onPointerMove: (event: PointerEvent<HTMLDivElement>) => {
            onHover?.(buckets[at(event)] ?? null)
            if (drag) setDrag({ ...drag, to: at(event) })
          },
          onPointerUp: finish,
          onPointerCancel: () => setDrag(null),
        })}
      >
        {buckets.map((bucket, index) => (
          <div
            key={bucket.label}
            title={`${formatNumber(bucket.value)} from ${formatDateTime(bucket.label, timezone)}`}
            onPointerEnter={() => onHover?.(bucket)}
            className={cx(
              'flex h-full min-w-0 flex-1 items-end hover:bg-sunken',
              ends && index >= ends[0] && index <= ends[1] && 'bg-accent-soft',
            )}
          >
            <div
              className={cx('w-full rounded-t-xs bg-accent', bucket.value > 0 && 'min-h-0.5')}
              style={{ height: `${(bucket.value / most) * 100}%` }}
            />
          </div>
        ))}
      </div>
      {children}
    </figure>
  )
}

/** The two ends of the time, below the bars. */
export function VolumeEnds({ buckets, timezone }: Pick<VolumeBarsProps, 'buckets' | 'timezone'>) {
  const first = buckets[0]
  const last = buckets.at(-1)
  return (
    <figcaption className="mt-1 flex justify-between text-xs text-muted tabular-nums">
      <span>{first && formatDateTime(first.label, timezone)}</span>
      <span>{last && formatDateTime(last.label, timezone)}</span>
    </figcaption>
  )
}
