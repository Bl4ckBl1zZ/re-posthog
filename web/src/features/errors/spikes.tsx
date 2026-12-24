import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { TextField } from '@/components/field'
import { Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatNumber } from '@/lib/format'

import { saveSpikes, type SpikeEvent, spikeEventsQuery, type SpikeSettings, spikesQuery } from './api'
import { SectionHead } from './section-head'

export function Spikes() {
  const { team } = useCurrentProject()
  const settings = useQuery(spikesQuery(team.id))
  return (
    <>
      <SectionHead title="Spike detection">
        Compares the last five minutes of each issue with the average of the hour before, and says when it is far above it.
      </SectionHead>
      <div className="flex flex-col gap-4">
        <Banner>
          A spike tells nobody by itself. Add a notification for “An issue is spiking” in{' '}
          <Link
            to="/project/$teamId/error_tracking/configuration"
            params={{ teamId: team.id }}
            search={{ section: 'alerting' }}
            className="text-accent underline hover:no-underline"
          >
            Alerting
          </Link>
          .
        </Banner>
        <Panel>
          {settings.data ? (
            <SpikesForm start={settings.data} />
          ) : settings.error ? (
            <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
          ) : (
            <LoadingState />
          )}
        </Panel>
        <RecentSpikes />
      </div>
    </>
  )
}

const FIELDS = [
  { name: 'snooze_duration_minutes', label: 'Snooze, in minutes', hint: 'Until the next message about the same issue', least: 5, most: 10_080 },
  { name: 'multiplier', label: 'Multiplier', hint: 'Times more often than usual', least: 1, most: 1000 },
  { name: 'threshold', label: 'Minimum', hint: 'Exceptions in five minutes', least: 1, most: 1_000_000 },
] as const

function SpikesForm({ start }: { start: SpikeSettings }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [values, setValues] = useState({
    multiplier: String(start.multiplier),
    threshold: String(start.threshold),
    snooze_duration_minutes: String(start.snooze_duration_minutes),
  })
  const save = useMutation({
    mutationFn: (body: SpikeSettings) => saveSpikes(team.id, body),
    onSuccess: (saved) => {
      client.setQueryData(spikesQuery(team.id).queryKey, saved)
      toast.success('Saved')
    },
  })
  const isValid = FIELDS.every(
    ({ name, least, most }) => /^\d{1,7}$/.test(values[name]) && Number(values[name]) >= least && Number(values[name]) <= most,
  )
  const isChanged = FIELDS.some(({ name }) => values[name] !== String(start[name]))
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!isValid) return
        save.mutate({
          multiplier: Number(values.multiplier),
          threshold: Number(values.threshold),
          snooze_duration_minutes: Number(values.snooze_duration_minutes),
        })
      }}
    >
      <div className="grid gap-4 sm:grid-cols-3">
        {FIELDS.map(({ name, label, hint }) => (
          <TextField
            key={name}
            label={label}
            hint={hint}
            inputMode="numeric"
            value={values[name]}
            onValueChange={(value) => setValues({ ...values, [name]: value })}
          />
        ))}
      </div>
      {save.error && <Banner tone="danger">{save.error.message}</Banner>}
      <div>
        <Button type="submit" variant="primary" disabled={!isValid || !isChanged} loading={save.isPending}>
          Save
        </Button>
      </div>
    </form>
  )
}

function RecentSpikes() {
  const { team } = useCurrentProject()
  const spikes = useQuery(spikeEventsQuery(team.id))
  const columns: Column<SpikeEvent>[] = [
    {
      id: 'issue',
      header: 'Issue',
      cell: ({ issue_id, issue_name }) => (
        <Link
          to="/project/$teamId/error_tracking/$issueId"
          params={{ teamId: team.id, issueId: issue_id }}
          className="rounded-sm font-medium wrap-anywhere hover:text-accent hover:underline"
        >
          {issue_name || 'Unknown error'}
        </Link>
      ),
    },
    { id: 'when', header: 'Detected', belowOnPhone: true, cell: ({ detected_at }) => <TimeAgo value={detected_at} />, sortValue: ({ detected_at }) => detected_at },
    { id: 'usual', header: 'Usual', align: 'right', belowOnPhone: true, cell: ({ computed_baseline }) => formatNumber(computed_baseline), sortValue: (one) => one.computed_baseline },
    { id: 'count', header: 'In five minutes', align: 'right', cell: ({ current_bucket_value }) => formatNumber(current_bucket_value), sortValue: (one) => one.current_bucket_value },
  ]
  return (
    <Panel flush title="Recent spikes">
      <DataTable
        label="Recent spikes"
        columns={columns}
        rows={spikes.data}
        rowKey={({ id }) => id}
        error={spikes.error}
        onRetry={() => void spikes.refetch()}
        defaultSort={{ column: 'when', descending: true }}
        empty={<EmptyState title="No spikes yet">Those of the last 90 days are listed here.</EmptyState>}
      />
    </Panel>
  )
}
