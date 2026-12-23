import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { MovedNote } from '@/components/moved-note'
import { PageHeader, Panel } from '@/components/page'
import { PasswordInput } from '@/components/password-input'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { formatDateTime, formatNumber, plural } from '@/lib/format'

import {
  backfillExport,
  type BatchExport,
  createExport,
  deleteExport,
  type ExportInput,
  exportKeys,
  exportQuery,
  type ExportRun,
  getRuns,
  testExport,
  updateExport,
} from './api'
import { RunBadge, StateBadge } from './destinations-page'

const formatBytes = (bytes: number) => {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit += 1
  }
  return `${value >= 100 || unit === 0 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`
}

function BackLink() {
  const teamId = useTeamId()
  return (
    <Link
      to="/project/$teamId/destinations"
      params={{ teamId }}
      search={{ tab: 'exports' }}
      className="hover:text-text"
    >
      Batch exports
    </Link>
  )
}

export function NewExportPage() {
  return (
    <>
      <PageHeader
        title="New batch export"
        description="Writes the events of each hour or day to a file in S3, or in a store that works like it."
        back={<BackLink />}
      />
      <Editor saved={null} />
    </>
  )
}

export function ExportPage() {
  const teamId = useTeamId()
  const { exportId } = useParams({ from: '/signed-in/project/$teamId/batch_exports/$exportId' })
  const navigate = useNavigate()
  const client = useQueryClient()
  const found = useQuery(exportQuery(teamId, exportId))
  const [open, setOpen] = useState<'delete' | 'backfill' | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: exportKeys(teamId) })
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => updateExport(teamId, exportId, { enabled }),
    onSuccess: async (_, enabled) => {
      await refresh()
      toast.success(enabled ? 'Export switched on' : 'Export switched off')
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
  const remove = useMutation({
    mutationFn: () => deleteExport(teamId, exportId),
    onSuccess: async () => {
      client.removeQueries({ queryKey: exportQuery(teamId, exportId).queryKey })
      await navigate({
        to: '/project/$teamId/destinations',
        params: { teamId },
        search: { tab: 'exports' },
      })
      await refresh()
      toast.success('Export deleted')
    },
  })
  if (found.error) return <ErrorState isPage error={found.error} onRetry={() => void found.refetch()} />
  if (!found.data) return <LoadingState />
  const saved = found.data
  return (
    <>
      <PageHeader
        title={saved.name}
        description={`${saved.interval === 'hour' ? 'Hourly' : 'Daily'} to ${saved.bucket}`}
        back={<BackLink />}
        actions={
          <>
            <StateBadge {...saved} />
            <Button onClick={() => setOpen('backfill')}>Export older events</Button>
            <Button loading={toggle.isPending} onClick={() => toggle.mutate(!saved.enabled)}>
              {saved.enabled ? 'Switch off' : 'Switch on'}
            </Button>
            <Button variant="danger" onClick={() => setOpen('delete')}>
              Delete
            </Button>
          </>
        }
      />
      <div className="flex flex-col gap-4">
        {saved.moved_note !== null && (
          <MovedNote note={saved.moved_note} start={() => toggle.mutate(true)} pending={toggle.isPending} />
        )}
        {saved.disabled_reason !== null && (
          <Banner tone="danger">
            This export was switched off. {saved.disabled_reason} The missing files are written when you switch it on
            again.
          </Banner>
        )}
        <Runs exportId={saved.id} />
        <Editor key={saved.id} saved={saved} />
      </div>
      <Backfill saved={saved} open={open === 'backfill'} onClose={() => setOpen(null)} />
      <ConfirmDialog
        open={open === 'delete'}
        onOpenChange={(isOpen) => setOpen(isOpen ? 'delete' : null)}
        title="Delete this export?"
        confirmLabel="Delete export"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        No more files are written. Those in the bucket stay.
      </ConfirmDialog>
    </>
  )
}

function Runs({ exportId }: { exportId: string }) {
  const teamId = useTeamId()
  const runs = useInfiniteQuery({
    queryKey: [...exportKeys(teamId), exportId, 'runs'],
    queryFn: ({ pageParam, signal }) => getRuns(teamId, exportId, pageParam, signal),
    initialPageParam: 0,
    getNextPageParam: ({ next }) => next,
  })
  return (
    <Panel
      title="Files"
      actions={
        <Button size="sm" loading={runs.isRefetching} onClick={() => void runs.refetch()}>
          Refresh
        </Button>
      }
      flush
    >
      <DataTable<ExportRun>
        label="Files"
        rows={runs.data?.pages.flatMap(({ results }) => results)}
        rowKey={(row) => row.id}
        error={runs.error}
        onRetry={() => void runs.refetch()}
        empty={<EmptyState title="No files yet">The first one is written when the current hour or day is over.</EmptyState>}
        columns={[
          { id: 'from', header: 'From (UTC)', cell: (row) => formatDateTime(row.data_from, 'UTC') },
          { id: 'state', header: 'State', cell: (row) => <RunBadge status={row.status} /> },
          {
            id: 'rows',
            header: 'Events',
            align: 'right',
            cell: (row) => (row.rows === null ? '' : formatNumber(row.rows)),
            belowOnPhone: true,
          },
          {
            id: 'bytes',
            header: 'Size',
            align: 'right',
            cell: (row) => (row.bytes === null ? '' : formatBytes(row.bytes)),
            belowOnPhone: true,
          },
          {
            id: 'details',
            header: 'File',
            cell: (row) => <span className="wrap-anywhere">{row.error ?? row.file ?? ''}</span>,
            belowOnPhone: true,
          },
          { id: 'done', header: 'Written', cell: (row) => <TimeAgo value={row.finished_at} empty="" />, belowOnPhone: true },
        ]}
      />
      {runs.hasNextPage && (
        <div className="p-3">
          <Button loading={runs.isFetchingNextPage} onClick={() => void runs.fetchNextPage()}>
            Show more
          </Button>
        </div>
      )}
    </Panel>
  )
}

function Backfill({ saved, open, onClose }: { saved: BatchExport; open: boolean; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const start = useMutation({
    mutationFn: ({ from, to }: { from: string; to: string }) => {
      // Both days are part of it.
      const end = new Date(`${to}T00:00:00Z`).getTime() + 86_400_000
      return backfillExport(teamId, saved.id, { from: `${from}T00:00:00Z`, to: new Date(end).toISOString() })
    },
    onSuccess: async ({ runs }) => {
      onClose()
      await client.invalidateQueries({ queryKey: exportKeys(teamId) })
      toast.success(`${plural(runs, 'file')} will be written`)
    },
  })
  return (
    <Dialog open={open} onOpenChange={(isOpen) => !isOpen && onClose()} title="Export older events">
      <Form<{ from: string; to: string }> onSubmit={start.mutate} error={start.error}>
        <p className="text-muted">
          Files that exist already are written again. Days are in UTC, and count when events were received.
        </p>
        <TextField label="First day" name="from" type="date" required />
        <TextField label="Last day" name="to" type="date" required />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={start.isPending}>
            Export
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

const draftOf = (saved: BatchExport | null): Required<ExportInput> => ({
  name: saved?.name ?? '',
  interval: saved?.interval ?? 'day',
  format: saved?.format ?? 'parquet',
  bucket: saved?.bucket ?? '',
  region: saved?.region ?? 'us-east-1',
  endpoint: saved?.endpoint ?? '',
  prefix: saved?.prefix ?? '',
  include_events: saved?.include_events ?? [],
  exclude_events: saved?.exclude_events ?? [],
  access_key_id: '',
  secret_access_key: '',
})

function Editor({ saved }: { saved: BatchExport | null }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [draft, setDraft] = useState(() => draftOf(saved))
  const [start, setStart] = useState(draft)
  const edit = (next: Partial<typeof draft>) => setDraft((before) => ({ ...before, ...next }))
  const isDirty = JSON.stringify(draft) !== JSON.stringify(start)
  const secretHint = !saved ? '' : saved.needs_key ? 'It did not come along from PostHog.' : 'Saved. Type to replace it.'
  const save = useMutation({
    mutationFn: (body: ExportInput) => (saved ? updateExport(teamId, saved.id, body) : createExport(teamId, body)),
    onSuccess: async (stored) => {
      const next = draftOf(stored)
      setDraft(next)
      setStart(next)
      await client.invalidateQueries({ queryKey: exportKeys(teamId) })
      toast.success(saved ? 'Changes saved' : 'Export created')
      if (!saved) {
        await navigate({
          to: '/project/$teamId/batch_exports/$exportId',
          params: { teamId, exportId: stored.id },
          ignoreBlocker: true,
        })
      }
    },
  })
  const test = useMutation({
    mutationFn: (body: ExportInput) => testExport(teamId, { ...body, ...(saved && { id: saved.id }) }),
  })
  return (
    <>
      <UnsavedGuard when={isDirty && !save.isPending} />
      <Form onSubmit={() => save.mutate(draft)} error={save.error ?? test.error}>
        <Panel title="Settings">
          <div className="grid max-w-3xl gap-4 sm:grid-cols-2">
            <TextField label="Name" name="name" value={draft.name} onValueChange={(name) => edit({ name })} required />
            <Field label="A file for every" name="interval">
              <Select
                value={draft.interval}
                options={[
                  { value: 'hour', label: 'Hour' },
                  { value: 'day', label: 'Day' },
                ]}
                onChange={(interval) => edit({ interval })}
              />
            </Field>
            <Field label="Format" name="format">
              <Select
                value={draft.format}
                options={[
                  { value: 'parquet', label: 'Parquet' },
                  { value: 'jsonl', label: 'JSON lines, with gzip' },
                ]}
                onChange={(format) => edit({ format })}
              />
            </Field>
            <TextField
              label="Folder (optional)"
              name="prefix"
              value={draft.prefix}
              onValueChange={(prefix) => edit({ prefix })}
            />
            <TextField
              label="Bucket"
              name="bucket"
              value={draft.bucket}
              onValueChange={(bucket) => edit({ bucket })}
              required
            />
            <TextField
              label="Region"
              name="region"
              value={draft.region}
              onValueChange={(region) => edit({ region })}
              required
            />
            <Field label="Address (optional)" name="endpoint" hint="For stores other than AWS, such as R2 or MinIO.">
              <Input
                value={draft.endpoint}
                onValueChange={(endpoint) => edit({ endpoint })}
                placeholder="https://"
              />
            </Field>
            <div className="hidden sm:block" />
            <Field label="Access key" name="access_key_id" hint="It only needs to write to the bucket.">
              <Input
                value={draft.access_key_id}
                onValueChange={(value) => edit({ access_key_id: value })}
                required={!saved}
                placeholder={secretHint}
                autoComplete="off"
              />
            </Field>
            <Field label="Secret key" name="secret_access_key">
              <PasswordInput
                value={draft.secret_access_key}
                onValueChange={(value) => edit({ secret_access_key: value })}
                required={!saved}
                placeholder={secretHint}
                autoComplete="off"
              />
            </Field>
            <Field label="Only these events (optional)" name="include_events">
              <MultiCombobox
                aria-label="Only these events"
                options={[]}
                values={draft.include_events}
                onChange={(names) => edit({ include_events: names })}
                placeholder="Type a name"
                allowCustom
              />
            </Field>
            <Field label="Without these events (optional)" name="exclude_events">
              <MultiCombobox
                aria-label="Without these events"
                options={[]}
                values={draft.exclude_events}
                onChange={(names) => edit({ exclude_events: names })}
                placeholder="Type a name"
                allowCustom
              />
            </Field>
          </div>
        </Panel>
        {test.data &&
          (test.data.ok ? (
            <Banner tone="success">A test file could be written.</Banner>
          ) : (
            <Banner tone="danger">{test.data.error}</Banner>
          ))}
        <div className="flex flex-wrap gap-2">
          <Button type="submit" variant="primary" loading={save.isPending} disabled={saved !== null && !isDirty}>
            {saved ? 'Save' : 'Create export'}
          </Button>
          <Button loading={test.isPending} onClick={() => test.mutate(draft)}>
            Test the connection
          </Button>
        </div>
      </Form>
    </>
  )
}
