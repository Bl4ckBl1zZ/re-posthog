import { useQuery } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Dialog } from '@/components/dialog'
import { Field } from '@/components/field'
import type { DateRange } from '@/lib/date-range'
import { useSettled } from '@/lib/use-settled'

import { attributeNamesQuery } from './api'
import { type LogColumn, moved } from './columns'
import { DEFAULT_SPAN_COLUMNS, SPAN_FIELDS, spanLabel } from './span-columns'

export function SpanColumnsDialog({
  columns,
  dateRange,
  onSave,
  onClose,
}: {
  columns: LogColumn[]
  dateRange: DateRange
  onSave: (columns: LogColumn[]) => void
  onClose: () => void
}) {
  const teamId = useTeamId()
  const [draft, setDraft] = useState(columns)
  const [search, setSearch] = useState('')
  const wanted = useSettled(search.trim())
  const own = useQuery(attributeNamesQuery(teamId, 'traces', 'log', dateRange, wanted))
  const resources = useQuery(attributeNamesQuery(teamId, 'traces', 'resource', dateRange, wanted))
  const has = (id: string) => draft.some((column) => column.id === id)
  const add = (id: string) => !has(id) && setDraft([...draft, { id }])
  const fields = Object.entries(SPAN_FIELDS).filter(([id]) => !has(id))
  const attributes = [
    ...(own.data?.results ?? []).map(({ name }) => ({ value: `attributes.${name}`, label: name, group: 'Span attributes' })),
    ...(resources.data?.results ?? []).map(({ name }) => ({ value: `resource_attributes.${name}`, label: name, group: 'Resource attributes' })),
  ].filter(({ value }) => !has(value))
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title="Configure columns">
      <div className="flex flex-col gap-4">
        <section>
          <h3 className="mb-1 font-semibold">Visible columns ({draft.length})</h3>
          {draft.length === 0 ? (
            <p className="text-muted">Add at least one column.</p>
          ) : (
            <ul aria-label="Visible columns" className="flex flex-col divide-y divide-line rounded-md border border-line">
              {draft.map((column, index) => {
                const label = spanLabel(column)
                return (
                  <li key={column.id} className="flex items-center gap-1 px-2 py-1">
                    <span className="min-w-0 flex-1 wrap-anywhere">{label}</span>
                    <IconButton
                      size="sm"
                      label={`Move ${label} up`}
                      disabled={index === 0}
                      icon={<ArrowUp size={14} aria-hidden />}
                      onClick={() => setDraft(moved(draft, index, -1))}
                    />
                    <IconButton
                      size="sm"
                      label={`Move ${label} down`}
                      disabled={index === draft.length - 1}
                      icon={<ArrowDown size={14} aria-hidden />}
                      onClick={() => setDraft(moved(draft, index, 1))}
                    />
                    <IconButton
                      size="sm"
                      label={`Remove ${label}`}
                      icon={<X size={14} aria-hidden />}
                      onClick={() => setDraft(draft.filter(({ id }) => id !== column.id))}
                    />
                  </li>
                )
              })}
            </ul>
          )}
        </section>
        <Field label="Add a built-in column">
          <Combobox
            // Empty again after each choice.
            key={`fields-${draft.length}`}
            options={fields.map(([value, { label }]) => ({ value, label }))}
            value={null}
            onChange={add}
            placeholder={fields.length === 0 ? 'All are visible' : 'Choose a column'}
            disabled={fields.length === 0}
          />
        </Field>
        <Field label="Add an attribute column">
          <Combobox
            key={`attributes-${draft.length}`}
            options={attributes}
            value={null}
            onChange={add}
            onSearch={setSearch}
            loading={own.isFetching || resources.isFetching}
            placeholder="Choose an attribute"
            searchPlaceholder="Search attributes…"
          />
        </Field>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="ghost" onClick={() => setDraft(DEFAULT_SPAN_COLUMNS)}>
            Reset to defaults
          </Button>
          <span className="flex-1" />
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" disabled={draft.length === 0} onClick={() => onSave(draft)}>
            Save
          </Button>
        </div>
      </div>
    </Dialog>
  )
}
