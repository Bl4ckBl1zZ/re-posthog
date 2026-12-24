import { useQuery } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, Pencil, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Input } from '@/components/field'
import type { DateRange } from '@/lib/date-range'
import { useSettled } from '@/lib/use-settled'

import { attributeNamesQuery } from './api'
import { DEFAULT_COLUMNS, FIXED, isColumn, labelOf, type LogColumn, moved } from './columns'

/** Order, names and choice of the columns. Nothing changes in the list until it is saved. */
export function ColumnsDialog({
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
  const [editing, setEditing] = useState<string | null>(null)
  const [path, setPath] = useState('')
  const [search, setSearch] = useState('')
  const wanted = useSettled(search.trim())
  const logs = useQuery(attributeNamesQuery(teamId, 'logs', 'log', dateRange, wanted))
  const resources = useQuery(attributeNamesQuery(teamId, 'logs', 'resource', dateRange, wanted))
  const has = (id: string) => draft.some((column) => column.id === id)
  const add = (id: string) => !has(id) && setDraft([...draft, { id }])
  const available = [
    ...Object.entries(FIXED).map(([id, { label }]) => ({ id, label, kind: 'Field' })),
    ...(logs.data?.results ?? []).map(({ name }) => ({ id: `attributes.${name}`, label: name, kind: 'Log attribute' })),
    ...(resources.data?.results ?? []).map(({ name }) => ({ id: `resource_attributes.${name}`, label: name, kind: 'Resource attribute' })),
  ].filter(({ id, label }) => !has(id) && label.toLowerCase().includes(wanted.toLowerCase()))
  const own = path.trim()
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title="Configure columns">
      <div className="flex flex-col gap-4">
        <section>
          <h3 className="mb-1 font-semibold">Visible columns ({draft.length})</h3>
          <ul aria-label="Visible columns" className="flex flex-col divide-y divide-line rounded-md border border-line">
            {draft.map((column, index) => {
              const label = labelOf(column)
              return (
                <li key={column.id} className="flex items-center gap-1 px-2 py-1">
                  <span className="min-w-0 flex-1">
                    {editing === column.id ? (
                      <Input
                        autoFocus
                        aria-label={`Name of ${label}`}
                        placeholder={labelOf({ id: column.id })}
                        value={column.name ?? ''}
                        onValueChange={(name) =>
                          setDraft(draft.map(({ name: _old, ...one }, at) => (at === index ? { ...one, ...(name !== '' && { name }) } : draft[at]!)))
                        }
                        onKeyDown={(event) => event.key === 'Enter' && setEditing(null)}
                        onBlur={() => setEditing(null)}
                      />
                    ) : (
                      <>
                        <span className="wrap-anywhere">{label}</span>
                        {column.id.includes('.') && <span className="ml-2 font-mono text-xs text-muted wrap-anywhere">{column.id}</span>}
                      </>
                    )}
                  </span>
                  <IconButton size="sm" label={`Rename ${label}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(column.id)} />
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
          <p className="mt-1 text-xs text-muted">Message is always the last column.</p>
        </section>
        <form
          className="flex items-end gap-2"
          onSubmit={(event) => {
            event.preventDefault()
            if (!isColumn(own)) return
            add(own)
            setPath('')
          }}
        >
          <span className="min-w-0 flex-1">
            <Input
              mono
              aria-label="Add a column"
              placeholder="attributes.http.route, resource_attributes.host.name or body.user.id"
              value={path}
              onValueChange={setPath}
            />
          </span>
          <Button type="submit" icon={<Plus size={14} aria-hidden />} disabled={!isColumn(own) || has(own)}>
            Add
          </Button>
        </form>
        <section>
          <h3 className="mb-1 font-semibold">Available columns</h3>
          <Input type="search" aria-label="Search columns" placeholder="Search columns…" value={search} onValueChange={setSearch} />
          <ul aria-label="Available columns" className="mt-2 max-h-60 overflow-y-auto rounded-md border border-line">
            {available.map(({ id, label, kind }) => (
              <li key={id}>
                <button type="button" onClick={() => add(id)} className="flex w-full items-center gap-2 px-2 py-1 text-left hover:bg-sunken">
                  <Plus size={14} aria-hidden className="shrink-0 text-muted" />
                  <span className="min-w-0 flex-1 truncate">{label}</span>
                  <span className="text-xs text-muted">{kind}</span>
                </button>
              </li>
            ))}
            {available.length === 0 && <li className="px-2 py-3 text-muted">{logs.isPending ? 'Loading…' : 'No other columns.'}</li>}
          </ul>
        </section>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="ghost" onClick={() => setDraft(DEFAULT_COLUMNS)}>
            Reset to defaults
          </Button>
          <span className="flex-1" />
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" onClick={() => onSave(draft)}>
            Save
          </Button>
        </div>
      </div>
    </Dialog>
  )
}
