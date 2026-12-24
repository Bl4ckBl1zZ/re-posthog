import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { Field, Input, TextField } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { PasswordInput } from '@/components/password-input'
import { isComplete } from '@/components/property-filter'
import { Select } from '@/components/select'
import { useEventChoices } from '@/components/series/api'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useSettled } from '@/lib/use-settled'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { type BatchExport, createExport, type ExportInput, exportKeys, exportQuery, testExport, updateExport } from './api'

const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'].map((label, day) => ({ value: String(day), label }))
const HOURS = Array.from({ length: 24 }, (_, hour) => ({ value: String(hour), label: `${String(hour).padStart(2, '0')}:00` }))

/** The first is what the server takes if nothing is chosen. */
const COMPRESSIONS = {
  parquet: [
    ['zstd', 'zstd'],
    ['snappy', 'snappy'],
    ['gzip', 'gzip'],
    ['lz4', 'lz4'],
    ['brotli', 'brotli'],
    ['none', 'No compression'],
  ],
  jsonl: [
    ['gzip', 'gzip'],
    ['none', 'No compression'],
  ],
} as const

/** The end is a time on the clock of the export, as people type it. */
const draftOf = (saved: BatchExport | null, timezone: string) => ({
  name: saved?.name ?? '',
  interval: saved?.interval ?? ('day' as const),
  timezone: saved?.timezone ?? timezone,
  start_hour: saved?.start_hour ?? 0,
  start_day: saved?.start_day ?? 0,
  end: saved?.ends_at ? toLocalInput(saved.ends_at, saved.timezone) : '',
  format: saved?.format ?? ('parquet' as const),
  compression: saved?.compression ?? '',
  encryption: saved?.encryption ?? '',
  kms_key_id: saved?.kms_key_id ?? '',
  bucket: saved?.bucket ?? '',
  region: saved?.region ?? 'us-east-1',
  endpoint: saved?.endpoint ?? '',
  prefix: saved?.prefix ?? '',
  include_events: saved?.include_events ?? [],
  exclude_events: saved?.exclude_events ?? [],
  filters: saved?.filters ?? [],
  access_key_id: '',
  secret_access_key: '',
})
type Draft = ReturnType<typeof draftOf>

const toInput = ({ end, filters, ...rest }: Draft): ExportInput => ({
  ...rest,
  filters: filters.filter(isComplete),
  ends_at: end === '' ? null : fromLocalInput(end, rest.timezone).toISOString(),
})

interface EditorProps {
  saved: BatchExport | null
  /** Only for a saved one, where the switch acts at once. */
  toggle?: { run: (enabled: boolean) => void; isPending: boolean }
}

/** When and what at the left, where to at the right. */
export function ExportEditor({ saved, toggle }: EditorProps) {
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const client = useQueryClient()
  const [start, setStart] = useState(() => draftOf(saved, team.timezone))
  const [draft, setDraft] = useState(start)
  const [enabled, setEnabled] = useState(true)
  const edit = (next: Partial<Draft>) => setDraft((before) => ({ ...before, ...next }))
  const isDirty = JSON.stringify(draft) !== JSON.stringify(start)
  const secretHint = !saved ? '' : saved.needs_key ? 'It did not come along from PostHog.' : 'Saved. Type to replace it.'
  const save = useMutation({
    mutationFn: () => {
      const { name, ...body } = toInput(draft)
      // The name of a saved one is changed in the head of the page.
      return saved ? updateExport(team.id, saved.id, body) : createExport(team.id, { ...body, name, enabled })
    },
    onSuccess: async (stored) => {
      const next = draftOf(stored, team.timezone)
      setDraft(next)
      setStart(next)
      client.setQueryData(exportQuery(team.id, stored.id).queryKey, stored)
      await client.invalidateQueries({ queryKey: exportKeys(team.id) })
      toast.success(saved ? 'Changes saved' : 'Export created')
      if (!saved) {
        await navigate({ to: '/project/$teamId/batch_exports/$exportId', params: { teamId: team.id, exportId: stored.id }, search: {}, ignoreBlocker: true })
      }
    },
  })
  const test = useMutation({
    mutationFn: () => testExport(team.id, { ...toInput(draft), ...(saved && { id: saved.id }) }),
  })
  const status = saved ? saved.enabled : enabled
  const isKms = draft.encryption === 'aws:kms'
  return (
    <>
      <UnsavedGuard when={isDirty && !save.isPending} />
      <Form onSubmit={() => save.mutate()} error={save.error ?? test.error}>
        <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.5fr)]">
          <div className="flex min-w-0 flex-col gap-4">
            <Panel title="Schedule">
              <div className="flex flex-col gap-4">
                <Switch
                  label="Enable export"
                  hint={status ? 'A file is written when its time is over.' : 'No files are written. Those that are missing are written when it is on again.'}
                  checked={status}
                  disabled={toggle?.isPending ?? false}
                  onChange={(next) => (toggle ? toggle.run(next) : setEnabled(next))}
                />
                <Field label="Interval" name="interval">
                  <Select<BatchExport['interval']>
                    value={draft.interval}
                    options={[
                      { value: 'hour', label: 'Hourly' },
                      { value: 'day', label: 'Daily' },
                      { value: 'week', label: 'Weekly' },
                    ]}
                    onChange={(interval) => edit({ interval })}
                  />
                </Field>
                {draft.interval !== 'hour' && (
                  <>
                    <div className="grid gap-4 sm:grid-cols-2">
                      {draft.interval === 'week' && (
                        <Field label="Starts on" name="start_day">
                          <Select value={String(draft.start_day)} options={DAYS} onChange={(day) => edit({ start_day: Number(day) })} />
                        </Field>
                      )}
                      <Field label="Starts at" name="start_hour">
                        <Select value={String(draft.start_hour)} options={HOURS} onChange={(hour) => edit({ start_hour: Number(hour) })} />
                      </Field>
                    </div>
                    <Field label="Time zone" name="timezone">
                      <Zones value={draft.timezone} onChange={(timezone) => edit({ timezone })} />
                    </Field>
                  </>
                )}
                <TextField
                  label="End date (optional)"
                  name="ends_at"
                  type="datetime-local"
                  value={draft.end}
                  onValueChange={(end) => edit({ end })}
                  hint={`On the clock of ${draft.timezone}. No files are written for the time after it.`}
                />
              </div>
            </Panel>
            <Panel title="Data">
              <div className="flex flex-col gap-4">
                <Field label="Only these events (optional)" name="include_events">
                  <Events label="Only these events" values={draft.include_events} onChange={(include_events) => edit({ include_events })} />
                </Field>
                <Field label="Without these events (optional)" name="exclude_events">
                  <Events label="Without these events" values={draft.exclude_events} onChange={(exclude_events) => edit({ exclude_events })} />
                </Field>
                <div role="group" aria-label="Filters" className="flex flex-col gap-1">
                  <h3 className="font-medium">Filters</h3>
                  <p className="text-xs text-muted">Only events that fit all of these are exported.</p>
                  <FilterBar teamId={team.id} groups={['event_properties', 'person_properties', 'cohorts']} filters={draft.filters} onChange={(filters) => edit({ filters })} />
                </div>
              </div>
            </Panel>
          </div>
          <div className="flex min-w-0 flex-col gap-4">
            <Panel title="S3" description="Or a store that works like it.">
              <div className="grid gap-4 sm:grid-cols-2">
                {!saved && (
                  <div className="sm:col-span-2">
                    <TextField label="Name" name="name" value={draft.name} onValueChange={(name) => edit({ name })} required />
                  </div>
                )}
                <TextField label="Bucket" name="bucket" value={draft.bucket} onValueChange={(bucket) => edit({ bucket })} required />
                <TextField label="Region" name="region" value={draft.region} onValueChange={(region) => edit({ region })} required />
                <TextField label="Folder (optional)" name="prefix" value={draft.prefix} onValueChange={(prefix) => edit({ prefix })} />
                <Field label="Address (optional)" name="endpoint" hint="For stores other than AWS, such as R2 or MinIO.">
                  <Input value={draft.endpoint} onValueChange={(endpoint) => edit({ endpoint })} placeholder="https://" />
                </Field>
                <Field label="Format" name="format">
                  <Select<BatchExport['format']>
                    value={draft.format}
                    options={[
                      { value: 'parquet', label: 'Parquet' },
                      { value: 'jsonl', label: 'JSON lines' },
                    ]}
                    // The ways to compress are not the same for both.
                    onChange={(format) => edit({ format, compression: '' })}
                  />
                </Field>
                <Field label="Compression" name="compression">
                  <Select
                    value={draft.compression || COMPRESSIONS[draft.format][0][0]}
                    options={COMPRESSIONS[draft.format].map(([value, label]) => ({ value, label }))}
                    onChange={(compression) => edit({ compression })}
                  />
                </Field>
                <Field label="Encryption" name="encryption">
                  <Select
                    value={draft.encryption || 'none'}
                    options={[
                      { value: 'none', label: 'As the bucket does it' },
                      { value: 'AES256', label: 'AES256' },
                      { value: 'aws:kms', label: 'aws:kms' },
                    ]}
                    onChange={(encryption) => edit({ encryption: encryption === 'none' ? '' : encryption, ...(encryption !== 'aws:kms' && { kms_key_id: '' }) })}
                  />
                </Field>
                {isKms ? (
                  <TextField label="KMS key ID" name="kms_key_id" value={draft.kms_key_id} onValueChange={(kms_key_id) => edit({ kms_key_id })} required hint="Its ID or ARN." />
                ) : (
                  <div className="hidden sm:block" />
                )}
                <Field label="Access key" name="access_key_id" hint="It only needs to write to the bucket.">
                  <Input value={draft.access_key_id} onValueChange={(value) => edit({ access_key_id: value })} required={!saved} placeholder={secretHint} autoComplete="off" />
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
              </div>
            </Panel>
            {test.data &&
              (test.data.ok ? <Banner tone="success">A test file could be written.</Banner> : <Banner tone="danger">{test.data.error}</Banner>)}
            <div>
              <Button loading={test.isPending} onClick={() => test.mutate()}>
                Test the connection
              </Button>
            </div>
          </div>
        </div>
        <div className="sticky bottom-0 z-10 flex flex-wrap justify-end gap-2 border-t border-line bg-page py-3">
          {isDirty && (
            <Button
              onClick={() => {
                setDraft(start)
                save.reset()
                test.reset()
              }}
            >
              Clear changes
            </Button>
          )}
          <Button type="submit" variant="primary" loading={save.isPending} disabledReason={saved !== null && !isDirty ? 'There is nothing to save.' : undefined}>
            {saved ? 'Save' : 'Create export'}
          </Button>
        </div>
      </Form>
    </>
  )
}

function Zones({ value, onChange }: { value: string; onChange: (zone: string) => void }) {
  const options = useMemo(() => [...new Set(['UTC', value, ...Intl.supportedValuesOf('timeZone')])].map((zone) => ({ value: zone, label: zone.replaceAll('_', ' ') })), [value])
  return <Combobox options={options} value={value} onChange={onChange} aria-label="Time zone" />
}

/** Names that the project has, and any other one that somebody types. */
function Events({ label, values, onChange }: { label: string; values: string[]; onChange: (names: string[]) => void }) {
  const { team } = useCurrentProject()
  const [text, setText] = useState('')
  const found = useEventChoices(team.id, useSettled(text))
  const names = [...new Set([...values, ...(found.data?.map(({ name }) => name) ?? [])])]
  return (
    <MultiCombobox
      aria-label={label}
      options={names.map((name) => ({ value: name, label: name }))}
      values={values}
      onChange={onChange}
      onSearch={setText}
      loading={found.isFetching}
      placeholder="Type a name"
      allowCustom
    />
  )
}
