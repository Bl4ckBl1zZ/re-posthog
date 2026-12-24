import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input } from '@/components/field'
import { PickBox } from '@/components/switch'
import { DataTable } from '@/components/table'
import { plural } from '@/lib/format'

import { type SharedMetric, sharedMetricsQuery } from './api'
import { MetricTypeBadge } from './metric-type'

interface SharedMetricsDialogProps {
  /** Ids of those that the experiment has already. */
  taken: readonly number[]
  pending: boolean
  error: Error | null
  onAdd: (metrics: SharedMetric[]) => void
  onClose: () => void
}

/** Picks one or more shared metrics for an experiment. */
export function SharedMetricsDialog({ taken, pending, error, onAdd, onClose }: SharedMetricsDialogProps) {
  const teamId = useTeamId()
  const metrics = useQuery(sharedMetricsQuery(teamId))
  const [search, setSearch] = useState('')
  const [tags, setTags] = useState<string[]>([])
  const [picked, setPicked] = useState<number[]>([])
  const all = metrics.data?.results
  const wanted = search.trim().toLowerCase()
  const shown = all?.filter(
    (metric) =>
      `${metric.name} ${metric.description ?? ''}`.toLowerCase().includes(wanted) && (tags.length === 0 || metric.tags.some((tag) => tags.includes(tag))),
  )
  const known = [...new Set((all ?? []).flatMap((metric) => metric.tags))].toSorted((a, b) => a.localeCompare(b))
  const free = (list: SharedMetric[]) => list.filter(({ id }) => !taken.includes(id)).map(({ id }) => id)
  const add = (ids: number[]) => setPicked([...new Set([...picked, ...ids])])
  const byTag = (tag: string) => {
    if (tags.includes(tag)) {
      setTags(tags.filter((one) => one !== tag))
      return
    }
    setTags([...tags, tag])
    add(free((all ?? []).filter((metric) => metric.tags.includes(tag))))
  }
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title="Select one or more shared metrics">
      <div className="flex flex-col gap-3">
        {error && <Banner tone="danger">{error.message}</Banner>}
        {all?.length === 0 ? (
          <Banner>
            <p>You don&apos;t have any shared metrics yet. They let you create reusable metrics that you can quickly add to any experiment.</p>
            <span className="mt-2 flex">
              <LinkButton size="sm" to="/project/$teamId/experiments/shared-metrics/new" params={{ teamId }} search={{}}>
                New shared metric
              </LinkButton>
            </span>
          </Banner>
        ) : (
          <>
            {taken.length > 0 && (
              <Banner>
                {plural(taken.length, 'shared metric')} {taken.length === 1 ? 'is' : 'are'} already in the experiment.
              </Banner>
            )}
            <Input type="search" aria-label="Search shared metrics" placeholder="Search shared metrics..." value={search} onValueChange={setSearch} />
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-medium">Quick select:</span>
              <Button size="sm" disabled={free(shown ?? []).length === 0} onClick={() => add(free(shown ?? []))}>
                All
              </Button>
              {picked.length > 0 && (
                <Button size="sm" onClick={() => setPicked([])}>
                  Clear
                </Button>
              )}
            </div>
            {known.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-medium">Select by tag:</span>
                {known.map((tag) => (
                  <Button key={tag} size="sm" aria-pressed={tags.includes(tag)} onClick={() => byTag(tag)}>
                    {tag}
                  </Button>
                ))}
                {tags.length > 0 && (
                  <Button size="sm" variant="ghost" onClick={() => setTags([])}>
                    Show all
                  </Button>
                )}
              </div>
            )}
            <div className="rounded-lg border border-line">
              <DataTable
                label="Shared metrics"
                rows={shown}
                rowKey={({ id }) => id}
                error={metrics.error}
                onRetry={() => void metrics.refetch()}
                empty={
                  <p className="px-4 py-6 text-muted">
                    {tags.length > 0 ? 'No shared metrics match the selected tags.' : 'No shared metrics match your search.'}
                  </p>
                }
                columns={[
                  {
                    id: 'pick',
                    header: 'Select',
                    hideHeader: true,
                    width: '2rem',
                    cell: ({ id, name }) =>
                      taken.includes(id) ? null : (
                        <PickBox
                          label={`Select ${name}`}
                          checked={picked.includes(id)}
                          onChange={() => setPicked(picked.includes(id) ? picked.filter((one) => one !== id) : [...picked, id])}
                        />
                      ),
                  },
                  {
                    id: 'name',
                    header: 'Name',
                    cell: ({ id, name }) => (
                      <span>
                        {name} {taken.includes(id) && <span className="text-muted">(already added)</span>}
                      </span>
                    ),
                  },
                  { id: 'description', header: 'Description', belowOnPhone: true, cell: ({ description }) => description },
                  {
                    id: 'tags',
                    header: 'Tags',
                    belowOnPhone: true,
                    cell: (metric) => (
                      <span className="flex flex-wrap gap-1">
                        {metric.tags.map((tag) => (
                          <Badge key={tag}>{tag}</Badge>
                        ))}
                      </span>
                    ),
                  },
                  { id: 'type', header: 'Type', cell: ({ query }) => <MetricTypeBadge metric={query} /> },
                ]}
              />
            </div>
            <Link className="self-start text-accent hover:underline" to="/project/$teamId/experiments" params={{ teamId }} search={{ tab: 'shared-metrics' }}>
              See all shared metrics
            </Link>
          </>
        )}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={pending}
            disabledReason={picked.length === 0 ? 'Please select at least one metric' : undefined}
            onClick={() => onAdd((all ?? []).filter(({ id }) => picked.includes(id)))}
          >
            {picked.length < 2 ? 'Add metric' : 'Add metrics'}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
