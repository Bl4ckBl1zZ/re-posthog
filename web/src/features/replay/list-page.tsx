import { keepPreviousData, useInfiniteQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { CirclePlay, ListFilter, ListVideo, Save, Settings, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { PageHeader } from '@/components/page'
import { EmptyState } from '@/components/states'
import { toast } from '@/components/toast'

import { listRecordings, type Recording } from './api'
import { FilterForm } from './filter-form'
import { countFilters, type Filters, ORDERS } from './filters'
import { DeleteDialog, NewPlaylist } from './recording-actions'
import { RecordingTable } from './recording-table'

const route = getRouteApi('/signed-in/project/$teamId/replay')

export function ListPage() {
  const { team } = useCurrentProject()
  const own = route.useSearch()
  // Whoever asks for one person wants to see that one, a colleague as well.
  const usual = ({ person, distinct_id }: Partial<Filters>) => team.test_account_filters_default_checked && !person && !distinct_id
  const filters = { ...own, withoutTests: own.withoutTests ?? usual(own) }
  const navigate = route.useNavigate()
  const isUsual = filters.withoutTests === usual(own)
  const count = countFilters({ ...own, withoutTests: undefined }) + (isUsual ? 0 : 1)
  const [isOpen, setIsOpen] = useState(false)
  const [isSaving, setIsSaving] = useState(false)
  const [isDeleting, setIsDeleting] = useState(false)
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set())
  const change = (next: Partial<Filters>) => {
    setPicked(new Set())
    void navigate({ search: { ...own, ...next } })
  }
  const list = useInfiniteQuery({
    queryKey: ['recordings', team.id, 'list', filters, team.timezone],
    queryFn: ({ pageParam, signal }) => listRecordings(team.id, filters, team.timezone, pageParam, signal),
    initialPageParam: null as string | null,
    getNextPageParam: ({ next }) => next,
    placeholderData: keepPreviousData,
  })
  const rows = list.data?.pages.flatMap(({ results }) => results)
  const { order = 'start_time', direction = 'desc' } = filters
  const toggle = ({ id }: Recording) => {
    const next = new Set(picked)
    if (!next.delete(id)) next.add(id)
    setPicked(next)
  }

  return (
    <>
      <PageHeader
        title="Session replay"
        description="Watch what people did in your product."
        actions={
          <>
            <LinkButton icon={<ListVideo size={14} aria-hidden />} to="/project/$teamId/replay/playlists" params={{ teamId: team.id }}>
              Playlists
            </LinkButton>
            <LinkButton icon={<Settings size={14} aria-hidden />} to="/project/$teamId/replay/settings" params={{ teamId: team.id }}>
              Settings
            </LinkButton>
          </>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <DateRangePicker
          value={{ date_from: filters.from ?? '-3d', date_to: filters.to ?? null }}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? 'all', to: date_to ?? undefined })}
        />
        <Button icon={<ListFilter size={14} aria-hidden />} aria-expanded={isOpen} onClick={() => setIsOpen(!isOpen)}>
          {count === 0 ? 'Filters' : `Filters (${count})`}
        </Button>
        {count > 0 && (
          <>
            <Button variant="ghost" onClick={() => change(cleared)}>
              Clear filters
            </Button>
            <Button variant="ghost" icon={<Save size={14} aria-hidden />} onClick={() => setIsSaving(true)}>
              Save filters
            </Button>
          </>
        )}
        {picked.size > 0 && (
          <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setIsDeleting(true)}>
            Delete {picked.size} selected
          </Button>
        )}
      </div>
      {isOpen && (
        <FilterForm
          key={JSON.stringify(filters)}
          filters={filters}
          onApply={(next) => {
            change({ ...next, withoutTests: next.withoutTests === usual(next) ? undefined : next.withoutTests })
            setIsOpen(false)
          }}
        />
      )}
      <RecordingTable
        label="Recordings"
        rows={rows}
        error={list.isFetchNextPageError ? null : list.error}
        onRetry={() => void list.refetch()}
        sort={{ column: order, descending: direction === 'desc' }}
        onSortChange={({ column, descending }) => {
          const next = ORDERS.find((name) => name === column)
          if (next) change({ order: next, direction: descending ? 'desc' : 'asc' })
        }}
        more={{
          hasMore: list.hasNextPage,
          isLoading: list.isFetchingNextPage,
          error: list.isFetchNextPageError ? list.error : null,
          load: () => void list.fetchNextPage(),
        }}
        action={{
          header: 'Select',
          cell: (row) => (
            <input
              type="checkbox"
              aria-label={`Select the recording of ${row.person_name ?? row.distinct_id}`}
              checked={picked.has(row.id)}
              onChange={() => toggle(row)}
              // Above the link that covers the row.
              className="relative z-1 size-4 align-middle accent-accent"
            />
          ),
        }}
        empty={
          count > 0 || filters.from ? (
            <EmptyState icon={<CirclePlay size={20} aria-hidden />} title="No recording fits">
              Change the filters or the dates.
            </EmptyState>
          ) : (
            <EmptyState
              icon={<CirclePlay size={20} aria-hidden />}
              title="No recordings in the last 3 days"
              action={
                <LinkButton to="/project/$teamId/replay/settings" params={{ teamId: team.id }}>
                  Recording settings
                </LinkButton>
              }
            >
              Once recording is on, sessions appear here a few seconds after they start.
            </EmptyState>
          )
        }
      />
      <NewPlaylist
        open={isSaving}
        onOpenChange={setIsSaving}
        title="Save filters"
        filters={{ search: filters }}
        onCreated={({ name }) => toast.success(`${name} is in the playlists`)}
      />
      <DeleteDialog ids={[...picked]} open={isDeleting} onOpenChange={setIsDeleting} onDeleted={() => setPicked(new Set())} />
    </>
  )
}

const cleared: Partial<Filters> = {
  min: undefined,
  max: undefined,
  active: undefined,
  events: undefined,
  errors: undefined,
  console: undefined,
  person: undefined,
  distinct_id: undefined,
  url: undefined,
  properties: undefined,
  withoutTests: undefined,
}
