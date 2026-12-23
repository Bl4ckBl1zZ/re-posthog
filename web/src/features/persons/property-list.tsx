import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button, IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'

import type { Properties } from './api'
import { type Kind, kindOf, KINDS, readValue, toText } from './values'

interface PropertyListProps {
  /** Whose properties these are, such as "Properties of Ada". */
  label: string
  properties: Properties
  onSet: (key: string, value: unknown) => Promise<unknown>
  onUnset: (key: string) => Promise<unknown>
}

/** The properties of a person or a group, which can be changed one by one. */
export function PropertyList({ label, properties, onSet, onUnset }: PropertyListProps) {
  const [search, setSearch] = useState('')
  const [withOwn, setWithOwn] = useState(true)
  /** `null` is a new property. */
  const [editing, setEditing] = useState<string | null | undefined>(undefined)
  const [removing, setRemoving] = useState<string | null>(null)
  const unset = useMutation({
    mutationFn: onUnset,
    onSuccess: (_, key) => {
      setRemoving(null)
      toast.success(`Removed ${key}`)
    },
  })
  const rows = useMemo(() => {
    const text = search.trim().toLowerCase()
    return Object.entries(properties).filter(
      ([key, value]) =>
        (withOwn || !key.startsWith('$')) &&
        (key.toLowerCase().includes(text) || toText(value).toLowerCase().includes(text)),
    )
  }, [properties, search, withOwn])
  const columns: Column<[string, unknown]>[] = [
    {
      id: 'key',
      header: 'Property',
      width: '16rem',
      cell: ([key]) => <span className="font-medium wrap-anywhere">{key}</span>,
      sortValue: ([key]) => key,
    },
    {
      id: 'value',
      header: 'Value',
      belowOnPhone: true,
      cell: ([, value]) => <span className="line-clamp-4 font-mono text-xs wrap-anywhere">{toText(value)}</span>,
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      width: '7rem',
      cell: ([key, value]) => (
        <span className="inline-flex">
          <CopyButton text={toText(value)} label={`Copy ${key}`} />
          <IconButton size="sm" label={`Change ${key}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(key)} />
          <IconButton size="sm" label={`Remove ${key}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setRemoving(key)} />
        </span>
      ),
    },
  ]
  return (
    <section aria-label={label} className="rounded-lg border border-line bg-surface">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-4 py-3">
        <div className="w-full sm:w-64">
          <Input aria-label="Search properties" placeholder="Search properties" value={search} onValueChange={setSearch} />
        </div>
        <Checkbox label="Show those set by SDKs" checked={withOwn} onChange={setWithOwn} />
        <span className="flex-1" />
        <Button icon={<Plus size={14} aria-hidden />} onClick={() => setEditing(null)}>
          Add property
        </Button>
      </div>
      <DataTable
        label={label}
        columns={columns}
        rows={rows}
        rowKey={([key]) => key}
        defaultSort={{ column: 'key', descending: false }}
        empty={<EmptyState title={search ? 'No property fits your search' : 'No properties yet'} />}
      />
      <Dialog
        open={editing !== undefined}
        onOpenChange={(open) => !open && setEditing(undefined)}
        title={editing === null ? 'Add a property' : 'Change a property'}
      >
        <PropertyForm
          key={editing ?? ''}
          name={editing ?? null}
          value={typeof editing === 'string' ? properties[editing] : ''}
          taken={(key) => editing === null && Object.hasOwn(properties, key)}
          onSet={onSet}
          onDone={() => setEditing(undefined)}
        />
      </Dialog>
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={`Remove ${removing ?? ''}?`}
        confirmLabel="Remove property"
        onConfirm={() => removing !== null && unset.mutate(removing)}
        pending={unset.isPending}
        error={unset.error}
      >
        The value is lost. The property comes back when your app sends it again. Events keep the value they have.
      </ConfirmDialog>
    </section>
  )
}

interface PropertyFormProps {
  name: string | null
  value: unknown
  taken: (key: string) => boolean
  onSet: (key: string, value: unknown) => Promise<unknown>
  onDone: () => void
}

function PropertyForm({ name, value, taken, onSet, onDone }: PropertyFormProps) {
  const [key, setKey] = useState(name ?? '')
  const [kind, setKind] = useState<Kind>(kindOf(value))
  const [text, setText] = useState(toText(value))
  const [problem, setProblem] = useState<string>()
  const set = useMutation({
    mutationFn: (next: { key: string; value: unknown }) => onSet(next.key, next.value),
    onSuccess: () => {
      toast.success('Saved')
      onDone()
    },
  })
  // A form with a field in error does not submit, so the error goes with the first change.
  const type = (next: string) => {
    setText(next)
    setProblem(undefined)
  }
  const save = () => {
    const read = readValue(kind, text)
    if ('problem' in read) return setProblem(read.problem)
    setProblem(undefined)
    set.mutate({ key: key.trim(), value: read.value })
  }
  return (
    <Form onSubmit={save} error={set.error}>
      <TextField
        label="Name"
        value={key}
        onValueChange={setKey}
        disabled={name !== null}
        required
        hint={taken(key.trim()) ? 'This property exists already. Saving changes it.' : undefined}
      />
      <Field label="Kind">
        <Select
          options={KINDS}
          value={kind}
          onChange={(next) => {
            setKind(next)
            setProblem(undefined)
            if (next === 'boolean') setText(text === 'true' ? 'true' : 'false')
          }}
        />
      </Field>
      <Field label="Value" error={problem}>
        {kind === 'boolean' ? (
          <Select
            options={[
              { value: 'true', label: 'True' },
              { value: 'false', label: 'False' },
            ]}
            value={text}
            onChange={setText}
          />
        ) : kind === 'number' ? (
          <Input value={text} onValueChange={type} inputMode="decimal" />
        ) : (
          <TextArea value={text} onChange={(event) => type(event.target.value)} mono={kind === 'json'} rows={kind === 'json' ? 6 : 2} />
        )}
      </Field>
      <DialogActions>
        <Button onClick={onDone}>Cancel</Button>
        <Button type="submit" variant="primary" loading={set.isPending}>
          Save
        </Button>
      </DialogActions>
    </Form>
  )
}
