import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ChevronDown } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import type { Tone } from '@/components/banner'
import { Button } from '@/components/button'
import { Menu, MenuChoice } from '@/components/menu'
import { displayName, LEVELS } from '@/features/auth/api'
import { membersQuery, projectMembersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'
import { formatDateTime, formatNumber } from '@/lib/format'

import { type Assignee, type Numbers, SEVERITIES, type Severity, type Status } from './api'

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

interface SeverityMenuProps {
  value: Severity | null
  onChange: (severity: Severity | null) => void
}

export function SeverityMenu({ value, onChange }: SeverityMenuProps) {
  return (
    <Menu
      trigger={
        <Button aria-label={`Severity: ${value === null ? 'None' : SEVERITY_LABELS[value]}`}>
          {value === null ? 'No severity' : <SeverityBadge severity={value} />}
          <ChevronDown size={14} aria-hidden />
        </Button>
      }
    >
      <MenuChoice
        label="Severity"
        value={value ?? ''}
        options={[
          { value: '', label: 'None' },
          ...SEVERITIES.map((severity) => ({ value: severity, label: SEVERITY_LABELS[severity] })),
        ]}
        onChange={(next) => onChange(SEVERITIES.find((severity) => severity === next) ?? null)}
      />
    </Menu>
  )
}

const PAGES = [
  ['Issues', '/project/$teamId/error_tracking'],
  ['Rules', '/project/$teamId/error_tracking/rules'],
  ['Source maps', '/project/$teamId/error_tracking/source-maps'],
] as const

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

interface AssigneeMenuProps {
  value: Assignee | null
  label?: string
  onChange: (assignee: Assignee | null) => void
}

export function AssigneeMenu({ value, label, onChange }: AssigneeMenuProps) {
  const { options, nameOf } = useAssignees()
  return (
    <Menu
      trigger={
        <Button aria-label={label ?? `Assignee: ${nameOf(value)}`}>
          {label ?? nameOf(value)}
          <ChevronDown size={14} aria-hidden />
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

/** Exceptions over time. The periods have odd lengths, so this is no time series chart. */
export function VolumeBars({ buckets, timezone }: { buckets: Numbers['volume_buckets']; timezone: string }) {
  const most = Math.max(1, ...buckets.map(({ value }) => value))
  const total = buckets.reduce((sum, { value }) => sum + value, 0)
  const first = buckets[0]
  const last = buckets.at(-1)
  return (
    <figure>
      <div
        role="img"
        aria-label={`${formatNumber(total)} exceptions, at most ${formatNumber(most)} in one of ${buckets.length} periods`}
        className="flex h-28 items-end gap-px border-b border-line"
      >
        {buckets.map(({ label, value }) => (
          <div
            key={label}
            title={`${formatNumber(value)} from ${formatDateTime(label, timezone)}`}
            className="flex h-full min-w-0 flex-1 items-end hover:bg-sunken"
          >
            <div
              className={cx('w-full rounded-t-xs bg-accent', value > 0 && 'min-h-0.5')}
              style={{ height: `${(value / most) * 100}%` }}
            />
          </div>
        ))}
      </div>
      <figcaption className="mt-1 flex justify-between text-xs text-muted tabular-nums">
        <span>{first && formatDateTime(first.label, timezone)}</span>
        <span>{last && formatDateTime(last.label, timezone)}</span>
      </figcaption>
    </figure>
  )
}
