import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ChevronsDownUp, ChevronsUpDown, History as HistoryIcon, Link2, Server } from 'lucide-react'
import { type ReactNode, useEffect, useId, useMemo, useRef, useState } from 'react'

import { useCurrentProject, useTeamId } from '@/app/session'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { displayName } from '@/features/auth/api'
import { membersQuery } from '@/features/settings/api'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import { type Activity, ACTIVITY_PAGE, type ActivityFilters, loadActivity, projectActivityPath } from './api'
import { Avatar } from './avatar'
import { diffLines, foldDiff, toText } from './diff'
import { capital, changesOf, itemLink, nounOf, nounsOf, toSentence, words } from './sentences'

/** Entries of the activity log, newest first, in pages. */
export function useActivity(path: string, filters: ActivityFilters, enabled = true) {
  return useInfiniteQuery({
    queryKey: ['activity', path, filters],
    queryFn: ({ pageParam, signal }) => loadActivity(path, filters, pageParam, signal),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => (last.length < ACTIVITY_PAGE ? null : (last.at(-1)?.id ?? null)),
    enabled,
  })
}

const who = (entry: Activity) => (entry.user ? displayName(entry.user) : entry.is_system ? 'The server' : 'A former member')

/** Who did what to which thing, with the old and the new value where they are known. */
function SentenceOf({ entry }: { entry: Activity }) {
  const teamId = useTeamId()
  const { verb, changes, kind, name } = toSentence(entry)
  const link = itemLink(entry, teamId)
  const thing = name ?? `this ${kind}`
  return (
    <>
      <strong className="font-semibold">{who(entry)}</strong> {verb}{' '}
      {changes.length === 1 && <>{changes[0]} on </>}
      {changes.length > 1 && (
        <>
          <ul className="list-disc pl-5">
            {changes.map((change) => (
              <li key={change}>{change}</li>
            ))}
          </ul>
          on{' '}
        </>
      )}
      {name !== undefined && `${kind} `}
      {link ? (
        <Link {...link} className="font-medium text-accent hover:underline">
          {thing}
        </Link>
      ) : (
        <span className="font-medium">{thing}</span>
      )}
    </>
  )
}

function Diff({ entry }: { entry: Activity }) {
  const changes = changesOf(entry.detail)
  if (changes.length === 0) return <p className="text-muted">This entry has no changes to compare.</p>
  return (
    <div className="flex flex-col gap-4">
      {changes.map((change) => (
        <section key={change.field} aria-label={capital(words(change.field))} className="min-w-0">
          <h3 className="mb-1 font-medium">{capital(words(change.field))}</h3>
          {change.hasValues ? (
            <ValueDiff before={change.before} after={change.after} />
          ) : (
            <p className="text-xs text-muted">The old and the new value were not kept.</p>
          )}
        </section>
      ))}
    </div>
  )
}

const LINES = {
  same: ['', ' '],
  removed: ['bg-danger-soft', '−'],
  added: ['bg-success-soft', '+'],
} as const

function ValueDiff({ before, after }: { before: unknown; after: unknown }) {
  const parts = useMemo(() => foldDiff(diffLines(toText(before), toText(after))), [before, after])
  return (
    <div tabIndex={0} role="region" aria-label="Old and new value" className="overflow-x-auto rounded-md border border-line bg-page py-1 font-mono text-xs leading-5">
      {parts.map((part, index) => {
        if (part.kind === 'hidden') {
          return (
            <p key={index} className="px-2 text-muted">
              … {plural(part.count, 'line')} the same
            </p>
          )
        }
        const [look, sign] = LINES[part.kind]
        return (
          <p key={index} className={cx('flex min-w-max px-2 whitespace-pre', look)}>
            <span className="w-4 shrink-0 text-muted select-none">{sign}</span>
            <span className="sr-only">{part.kind === 'same' ? '' : `${part.kind}: `}</span>
            {part.text}
          </p>
        )
      })}
    </div>
  )
}

/** The entry that a link points to: `#activity=<id>`. */
export const activityInAddress = (): number | null => {
  const id = /activity=(\d+)/.exec(window.location.hash)?.[1]
  return id === undefined ? null : Number(id)
}

function copyLink(id: number) {
  const url = new URL(window.location.href)
  url.hash = `activity=${id}`
  copyText(url.href).then(
    () => toast.success('Link copied'),
    () => toast.error('Could not copy', 'The browser did not allow it.'),
  )
}

/** One entry: who, what and when. It opens to the values before and after. */
export function ActivityRow({ entry, place, isTarget = false }: { entry: Activity; place?: string | undefined; isTarget?: boolean }) {
  const [open, setOpen] = useState(isTarget)
  const [tab, setTab] = useState<'diff' | 'raw'>('diff')
  const row = useRef<HTMLLIElement>(null)
  const details = useId()
  useEffect(() => {
    if (isTarget) row.current?.scrollIntoView({ block: 'center' })
  }, [isTarget])
  return (
    <li ref={row} className={cx('group rounded-md border px-2', open ? 'border-line' : 'border-transparent', isTarget && 'bg-accent-soft/50')}>
      <div className="flex items-start gap-2 py-3">
        {entry.user || !entry.is_system ? (
          <Avatar person={entry.user} size="lg" />
        ) : (
          <span aria-hidden className="flex size-8 shrink-0 items-center justify-center rounded-full bg-sunken text-muted">
            <Server size={16} />
          </span>
        )}
        <div className="min-w-0 flex-1">
          <div className="wrap-anywhere">
            <SentenceOf entry={entry} />
          </div>
          <div className="mt-1 flex flex-wrap gap-x-2 text-xs text-muted">
            <TimeAgo value={entry.created_at} />
            {place !== undefined && <span>{place}</span>}
          </div>
        </div>
        <span className="opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100 pointer-coarse:opacity-100">
          <IconButton size="sm" label="Copy link to this activity" icon={<Link2 size={14} aria-hidden />} onClick={() => copyLink(entry.id)} />
        </span>
        <IconButton
          size="sm"
          label={open ? 'Collapse activity details' : 'Expand activity details'}
          aria-expanded={open}
          aria-controls={open ? details : undefined}
          icon={open ? <ChevronsDownUp size={14} aria-hidden /> : <ChevronsUpDown size={14} aria-hidden />}
          onClick={() => setOpen(!open)}
        />
      </div>
      {open && (
        <div id={details} className="pb-3">
          <Tabs
            label="Details"
            value={tab}
            onChange={setTab}
            tabs={[
              { value: 'diff', label: 'Diff', content: <Diff entry={entry} /> },
              {
                value: 'raw',
                label: 'Raw',
                content: (
                  <pre tabIndex={0} role="region" aria-label="Raw entry" className="overflow-x-auto font-mono text-xs leading-5">
                    {JSON.stringify(entry, null, 2)}
                  </pre>
                ),
              },
            ]}
          />
        </div>
      )}
    </li>
  )
}

type ActivityPages = ReturnType<typeof useActivity>

/** The list below the filters: loading, a fault, nothing, or the entries and a button for older ones. */
export function ActivityList({ pages, empty, placeOf }: { pages: ActivityPages; empty: ReactNode; placeOf?: (entry: Activity) => string | undefined }) {
  const [target] = useState(activityInAddress)
  const rows = pages.data?.pages.flat()
  if (pages.error && !rows) return <ErrorState error={pages.error} onRetry={() => void pages.refetch()} />
  if (!rows) return <LoadingState label="Loading the activity…" />
  if (rows.length === 0) return empty
  return (
    <>
      <ul aria-label="Activity" className="flex flex-col gap-px">
        {rows.map((entry) => (
          <ActivityRow key={entry.id} entry={entry} place={placeOf?.(entry)} isTarget={entry.id === target} />
        ))}
      </ul>
      <div className="flex min-h-10 flex-col items-center justify-center gap-2 py-3 text-muted">
        {pages.isFetchNextPageError && <span className="text-danger">{pages.error?.message}</span>}
        {pages.hasNextPage ? (
          <Button loading={pages.isFetchingNextPage} onClick={() => void pages.fetchNextPage()}>
            Load more
          </Button>
        ) : (
          'No more results'
        )}
      </div>
    </>
  )
}

/** The activity of one thing, or of all things of a kind if no id is given. */
export function ItemHistory({ scope, itemId }: { scope: string; itemId?: string | undefined }) {
  const { project, team, organization, isAdmin } = useCurrentProject()
  const [person, setPerson] = useState('')
  const members = useQuery(membersQuery(organization.id))
  const pages = useActivity(projectActivityPath(project.id), { scope, item_id: itemId, user: person || undefined })
  const noun = nounOf(scope)
  const all = isAdmin && (
    <LinkButton size="sm" to="/project/$teamId/settings/activity" params={{ teamId: team.id }}>
      Browse all activity
    </LinkButton>
  )
  return (
    <section aria-label="Activity" className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p>
          Activity on <strong className="font-semibold">{itemId === undefined ? `all ${nounsOf(scope)}` : `this ${noun}`}</strong>
        </p>
        <Combobox
          aria-label="Person"
          inline
          options={[
            { value: '', label: 'Any user' },
            ...(members.data ?? []).map(({ user }) => ({ value: user.uuid, label: displayName(user), description: user.email })),
          ]}
          value={person}
          onChange={setPerson}
        />
      </div>
      <ActivityList
        pages={pages}
        empty={
          <EmptyState
            icon={<HistoryIcon size={20} aria-hidden />}
            title="No activity yet"
            action={
              person === '' ? (
                all
              ) : (
                <Button size="sm" onClick={() => setPerson('')}>
                  Clear user filter
                </Button>
              )
            }
          >
            History shows changes to {itemId === undefined ? nounsOf(scope) : `this ${noun}`}. After somebody makes one, you see it here.
          </EmptyState>
        }
      />
    </section>
  )
}
