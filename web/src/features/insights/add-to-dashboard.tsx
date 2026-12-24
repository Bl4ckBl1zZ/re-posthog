import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { House, Pin, User } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryNode } from '@/api/query'
import { useMe, useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { Tooltip } from '@/components/tooltip'
import { createDashboard, dashboardsQuery, type DashboardSummary, homeQuery } from '@/features/dashboards/api'
import { plural } from '@/lib/format'

import { createInsight, type Insight, insightQuery, putOnDashboard } from './api'

interface AddToDashboardProps {
  /** Number of a saved insight. */
  insightId?: number
  /** A query that is not saved: the first "Add" saves it as an insight. */
  query?: object
  /** Name of the insight that is made of `query`. */
  name?: string
  open: boolean
  onClose: () => void
}

/** The dashboards that show an insight. "Add" and "Remove" act at once. */
export function AddToDashboard({ open, onClose, ...props }: AddToDashboardProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Add to dashboard" size="lg">
      <Dashboards onClose={onClose} {...props} />
    </Dialog>
  )
}

function Dashboards({ insightId, query, name = '', onClose }: Omit<AddToDashboardProps, 'open'>) {
  const teamId = useTeamId()
  const me = useMe()
  const client = useQueryClient()
  const [search, setSearch] = useState('')
  /** Name of a new dashboard while somebody types it. */
  const [newName, setNewName] = useState<string | null>(null)
  /** The insight that was made of `query` by the first "Add". */
  const [made, setMade] = useState<Insight | null>(null)
  const id = insightId ?? made?.id
  const saved = useQuery({ ...insightQuery(teamId, String(id ?? '')), enabled: id !== undefined })
  const all = useQuery(dashboardsQuery(teamId))
  const home = useQuery(homeQuery(teamId)).data?.primary_dashboard
  const [first, setFirst] = useState<readonly number[] | null>(null)
  const on = saved.data?.dashboards ?? made?.dashboards ?? []
  // Those that had it when the window opened are on top, and rows do not jump under the pointer.
  if (first === null && (id === undefined || saved.data)) setFirst(on)

  const keep = (insight: Insight) => {
    client.setQueryData(insightQuery(teamId, String(insight.id)).queryKey, insight)
    client.setQueryData<Insight>(insightQuery(teamId, insight.short_id).queryKey, (before) => ({ ...before, ...insight }))
    void client.invalidateQueries({ queryKey: ['insights', teamId, 'list'] })
    void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
  }
  const place = async (dashboard: number, isOn: boolean) => {
    if (id !== undefined) return putOnDashboard(teamId, id, dashboard, isOn)
    const insight = await createInsight(teamId, { name, query: query as QueryNode, dashboards: [dashboard] })
    setMade(insight)
    return insight
  }
  const change = useMutation({
    mutationFn: ({ dashboard, isOn }: { dashboard: number; isOn: boolean }) => place(dashboard, isOn),
    onSuccess: keep,
  })
  const createNew = useMutation({
    mutationFn: async (title: string) => place((await createDashboard(teamId, { name: title })).id, true),
    onSuccess: (insight) => {
      keep(insight)
      setFirst(insight.dashboards)
      setNewName(null)
      setSearch('')
    },
  })

  if (all.error && !all.data) return <ErrorState error={all.error} onRetry={() => void all.refetch()} />
  if (saved.error && !saved.data) return <ErrorState error={saved.error} onRetry={() => void saved.refetch()} />
  const words = search.trim().toLowerCase()
  const isLoading = !all.data || (id !== undefined && !saved.data && !made)
  const found = (all.data?.results ?? []).filter((item) => item.name.toLowerCase().includes(words))
  const rows = found.toSorted((a, b) => Number(first?.includes(b.id) ?? false) - Number(first?.includes(a.id) ?? false))
  const isBusy = change.isPending || createNew.isPending
  const problem = change.error ?? createNew.error
  return (
    <div className="flex flex-col gap-2">
      <Input type="search" autoFocus aria-label="Search for dashboards" placeholder="Search for dashboards…" value={search} onValueChange={setSearch} />
      <p className="text-muted" role="status">
        This insight is on <strong className="text-text">{plural(on.length, 'dashboard')}</strong>
      </p>
      {problem && <Banner tone="danger">{problem.message}</Banner>}
      <div className="h-[min(26rem,50dvh)] overflow-y-auto">
        {isLoading ? (
          <div className="flex flex-col gap-3 py-2">
            {Array.from({ length: 8 }, (_, index) => (
              <Skeleton key={index} className="h-6 w-full" />
            ))}
          </div>
        ) : rows.length === 0 ? (
          <EmptyState title={words ? 'No dashboard fits' : 'No dashboards yet'} />
        ) : (
          <ul aria-label="Dashboards">
            {rows.map((item) => {
              const isOn = on.includes(item.id)
              return (
                <Row
                  key={item.id}
                  item={item}
                  isMine={item.created_by !== null && item.created_by.email === me.email}
                  isHome={item.id === home}
                  isOn={isOn}
                  isLoading={change.isPending && change.variables.dashboard === item.id}
                  isBusy={isBusy}
                  onChange={() => change.mutate({ dashboard: item.id, isOn: !isOn })}
                />
              )
            })}
          </ul>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-line pt-3">
        <div className="min-w-0 flex-1">
          {newName === null ? (
            <Button disabled={isLoading} onClick={() => setNewName(search.trim())}>
              Add to a new dashboard
            </Button>
          ) : (
            <form
              className="flex max-w-sm items-center gap-2"
              onSubmit={(event) => {
                event.preventDefault()
                event.stopPropagation()
                if (newName.trim()) createNew.mutate(newName.trim())
              }}
            >
              <Input autoFocus aria-label="Name of the new dashboard" placeholder="Name of the dashboard" maxLength={400} value={newName} onValueChange={setNewName} />
              <Button type="submit" disabled={newName.trim() === ''} loading={createNew.isPending}>
                Create and add
              </Button>
            </form>
          )}
        </div>
        <Button onClick={onClose}>Close</Button>
      </div>
    </div>
  )
}

interface RowProps {
  item: DashboardSummary
  isMine: boolean
  isHome: boolean
  isOn: boolean
  isLoading: boolean
  isBusy: boolean
  onChange: () => void
}

function Row({ item, isMine, isHome, isOn, isLoading, isBusy, onChange }: RowProps) {
  const teamId = useTeamId()
  const name = item.name || 'Untitled'
  return (
    <li className="flex h-10 items-center gap-2">
      <Link to="/project/$teamId/dashboard/$dashboardId" params={{ teamId, dashboardId: item.id }} title={name} className="truncate text-accent hover:underline">
        {name}
      </Link>
      {item.pinned && <Mark label="Pinned dashboard" icon={<Pin size={14} aria-hidden />} />}
      {isMine && <Mark label="Your dashboard" icon={<User size={14} aria-hidden />} />}
      {isHome && <Mark label="Shown on the home page of the project" icon={<House size={14} aria-hidden />} />}
      <span className="flex-1" />
      <Button size="sm" variant={isOn ? 'danger' : 'secondary'} aria-label={`${isOn ? 'Remove from' : 'Add to'} ${name}`} loading={isLoading} disabled={isBusy && !isLoading} onClick={onChange}>
        {isOn ? 'Remove' : 'Add'}
      </Button>
    </li>
  )
}

function Mark({ label, icon }: { label: string; icon: ReactNode }) {
  return (
    <Tooltip content={label}>
      <span role="img" aria-label={label} className="shrink-0 text-muted">
        {icon}
      </span>
    </Tooltip>
  )
}
