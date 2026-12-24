import { ArrowDown, ArrowUp, ExternalLink, ListFilter, Pencil, Plus, Trash2 } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button, IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { RadioGroup } from '@/components/radio-group'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { WithIcon } from '@/components/value-icon'
import { cx } from '@/lib/cx'
import { describeEvent, propertyLabel } from '@/lib/labels'

import type { Properties } from './api'
import { JsonView } from './json-view'
import { useHidden } from './preferences'
import { readTyped, toText } from './values'

export type PropertyKind = 'event' | 'person' | 'group' | 'session'
type Plain = string | number | boolean

/** What people look for first in an event of this name. */
const FIRST: Record<string, readonly string[]> = {
  $pageview: ['$current_url', 'title', '$referrer'],
  $pageleave: ['$current_url', 'title', '$referrer'],
  $screen: ['$screen_name'],
  $groupidentify: ['$group_type', '$group_key', '$group_set'],
  $set: ['$set', '$set_once'],
  $exception: ['$exception_types', '$exception_values', '$exception_functions', '$exception_sources'],
  $web_vitals: ['FCP', 'CLS', 'INP', 'LCP'].flatMap((name) => [`$web_vitals_${name}_value`, `$web_vitals_${name}_event`]),
}

/** Set by an SDK or the server, and not by the app. */
export const isOfSdk = (key: string) => key.startsWith('$')

interface PropertiesTableProps {
  /** Says whose properties these are, for screen readers. */
  label: string
  kind: PropertyKind
  properties: Properties
  /** Name of the event that they belong to: what matters for it comes first. */
  event?: string | undefined
  /** Search and the two switches above the table. */
  tools?: boolean
  /** With it, values can be changed by a click on them. */
  onSet?: (key: string, value: unknown) => Promise<unknown>
  onUnset?: (key: string) => Promise<unknown>
  /** With it, each plain value has a button to filter by it. */
  onFilter?: ((key: string, value: Plain) => void) | undefined
  /** Without a frame of its own, inside a row or a card. */
  embedded?: boolean
}

const typeOf = (value: unknown) => (value === null ? 'null' : Array.isArray(value) ? 'array' : typeof value)
const isPlain = (value: unknown): value is Plain => ['string', 'number', 'boolean'].includes(typeof value)

/** Names and values, as they are shown everywhere: events, persons, groups. */
export function PropertiesTable({ label, kind, properties, event, tools = false, onSet, onUnset, onFilter, embedded = false }: PropertiesTableProps) {
  const [search, setSearch] = useState('')
  const [noSdk, setNoSdk] = useHidden('sdk')
  const [noEmpty, setNoEmpty] = useHidden('empty')
  const [descending, setDescending] = useState(false)
  const [removing, setRemoving] = useState<string | null>(null)
  const unset = useMutation({
    mutationFn: async (key: string) => onUnset?.(key),
    onSuccess: (_, key) => {
      setRemoving(null)
      toast.success(`Property ${key} deleted`)
    },
  })
  const hidesSdk = tools && noSdk
  const hidesEmpty = tools && noEmpty
  const rows = useMemo(() => {
    const text = search.trim().toLowerCase()
    const first = (event !== undefined && FIRST[event]) || []
    const place = (key: string) => (first.includes(key) ? first.indexOf(key) : first.length)
    return Object.entries(properties)
      .map(([key, value]) => ({ key, value, name: propertyLabel(key, kind) }))
      .filter(({ key, value }) => !(hidesSdk && isOfSdk(key)) && !(hidesEmpty && (value === null || value === '')))
      .filter(({ key, value, name }) => [key, name, toText(value)].some((part) => part.toLowerCase().includes(text)))
      .sort((a, b) => place(a.key) - place(b.key) || (descending ? b : a).name.localeCompare((descending ? a : b).name))
  }, [properties, search, event, kind, hidesSdk, hidesEmpty, descending])
  const isNarrow = search !== '' || hidesSdk || hidesEmpty
  const Direction = descending ? ArrowDown : ArrowUp
  return (
    <section aria-label={label}>
      {tools && (
        <div className="mb-2 flex flex-wrap items-center gap-x-3 gap-y-2">
          <div className="w-full sm:w-64">
            <Input type="search" aria-label="Search properties" placeholder="Search property keys and values" value={search} onValueChange={setSearch} />
          </div>
          <div className="rounded-md border border-line px-2.5 py-1.5">
            <Checkbox label="Hide SDK properties" checked={noSdk} onChange={setNoSdk} />
          </div>
          <div className="rounded-md border border-line px-2.5 py-1.5">
            <Checkbox label="Hide empty values" checked={noEmpty} onChange={setNoEmpty} />
          </div>
          <span className="flex-1" />
          {onSet && <NewProperty properties={properties} onSet={onSet} />}
        </div>
      )}
      {rows.length === 0 ? (
        <div className={cx('flex items-center gap-2 px-4 py-6 text-muted', !embedded && 'rounded-lg border border-line bg-surface')}>
          {isNarrow ? (
            <>
              No properties found
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setSearch('')
                  setNoSdk(false)
                  setNoEmpty(false)
                }}
              >
                Clear filters
              </Button>
            </>
          ) : (
            'No properties set yet'
          )}
        </div>
      ) : (
        // Positioned: hidden labels would otherwise widen the page.
        <div className={cx('relative overflow-x-auto', !embedded && 'rounded-lg border border-line bg-surface')}>
          <table aria-label={label} className="w-full border-separate border-spacing-0 [&_td]:border-b [&_td]:border-line [&_tr:last-child_td]:border-b-0">
            <thead className={cx(embedded && 'sr-only')}>
              <tr className="text-left text-xs text-muted [&_th]:h-8 [&_th]:border-b [&_th]:border-line [&_th]:px-3 [&_th]:font-medium [&_th:first-child]:pl-4">
                <th scope="col" aria-sort={descending ? 'descending' : 'ascending'} className="w-64 max-sm:w-32">
                  <button type="button" onClick={() => setDescending(!descending)} className="-mx-1 inline-flex h-6 items-center gap-1 rounded-sm px-1 text-text">
                    Key
                    <Direction size={12} aria-hidden />
                  </button>
                </th>
                <th scope="col">Value</th>
                <th scope="col">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map(({ key, value, name }) => (
                <tr key={key} className="hover:bg-sunken/60 [&_td]:px-3 [&_td]:py-1 [&_td]:align-middle [&_td:first-child]:pl-4 [&_td:last-child]:pr-4">
                  <td className="w-64 max-w-64 max-sm:w-32 max-sm:max-w-32">
                    <PropertyName name={key} label={name} />
                  </td>
                  <td>
                    {/* What an SDK has set, it would set again. */}
                    <Value name={key} value={value} {...(onSet && !isOfSdk(key) && { onSet: (next: unknown) => onSet(key, next) })} />
                  </td>
                  <td className="w-px whitespace-nowrap">
                    <span className="inline-flex">
                      {onFilter && isPlain(value) && (
                        <IconButton size="sm" label={`Filter by this ${key}`} icon={<ListFilter size={14} aria-hidden />} onClick={() => onFilter(key, value)} />
                      )}
                      <CopyButton text={toText(value)} label={`Copy ${key}`} />
                      {onUnset && !isOfSdk(key) && (
                        <IconButton size="sm" label={`Delete ${key}`} icon={<Trash2 size={14} className="text-danger" aria-hidden />} onClick={() => setRemoving(key)} />
                      )}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title={`Delete property ${removing ?? ''}?`}
        confirmLabel="Delete"
        onConfirm={() => removing !== null && unset.mutate(removing)}
        pending={unset.isPending}
        error={unset.error}
      >
        This cannot be undone. The property comes back when your app sends it again. Events keep the value they have.
      </ConfirmDialog>
    </section>
  )
}

/** The name that people know. The one in the data is in the help. */
export function PropertyName({ name, label }: { name: string; label: string }) {
  if (name === label) return <span className="font-medium wrap-anywhere">{name}</span>
  return (
    <Tooltip
      content={
        <>
          <span className="font-mono">{name}</span>
          {describeEvent(name) !== undefined && <span className="mt-1 block">{describeEvent(name)}</span>}
        </>
      }
    >
      <span tabIndex={0} className="rounded-sm font-medium wrap-anywhere">
        {label}
      </span>
    </Tooltip>
  )
}

const isAddress = (value: unknown): value is string => typeof value === 'string' && /^https?:\/\/\S+$/i.test(value) && URL.canParse(value)

interface ValueProps {
  name: string
  value: unknown
  onSet?: (value: unknown) => Promise<unknown>
}

/** Click, type, Enter. Leaving the box or Escape gives up. */
function Value({ name, value, onSet }: ValueProps) {
  const [editing, setEditing] = useState(false)
  const set = useMutation({
    mutationFn: async (next: unknown) => onSet?.(next),
    onSuccess: () => toast.success(`Property ${name} updated`),
    onError: (error) => toast.error(`Could not change ${name}`, error.message),
  })
  const save = (next: unknown) => {
    setEditing(false)
    if (next !== value) set.mutate(next)
  }
  const type = typeOf(value)
  if (type === 'object' || type === 'array') return <JsonView value={value} />
  if (editing) return <ValueBox name={name} value={value} onSave={save} onCancel={() => setEditing(false)} />
  const text = <span className="line-clamp-6 text-left wrap-anywhere">{value === null ? 'null' : <WithIcon property={name} value={value}>{toText(value)}</WithIcon>}</span>
  const pencil = <Pencil size={12} aria-hidden className="shrink-0 text-muted" />
  const button = 'inline-flex min-w-0 items-center gap-1.5 rounded-sm hover:bg-sunken disabled:opacity-50'
  let shown: ReactNode
  if (isAddress(value)) {
    shown = (
      <span className="inline-flex min-w-0 items-center gap-1">
        <a href={value} target="_blank" rel="noreferrer noopener" className="inline-flex min-w-0 items-center gap-1 text-accent hover:underline">
          {text}
          <ExternalLink size={12} aria-hidden className="shrink-0" />
        </a>
        {onSet && <IconButton size="sm" label={`Change ${name}`} icon={pencil} loading={set.isPending} onClick={() => setEditing(true)} />}
      </span>
    )
  } else if (!onSet) shown = text
  else if (type === 'boolean' || type === 'null') {
    shown = (
      <Menu
        trigger={
          <button type="button" disabled={set.isPending} className={button}>
            <span className="sr-only">Change {name}: </span>
            {text}
            {pencil}
          </button>
        }
      >
        <MenuItem onSelect={() => save(true)}>true</MenuItem>
        <MenuItem onSelect={() => save(false)}>false</MenuItem>
        <MenuItem danger onSelect={() => save(null)}>
          null
        </MenuItem>
        <MenuItem onSelect={() => setEditing(true)}>Type as text…</MenuItem>
      </Menu>
    )
  } else {
    shown = (
      <button type="button" disabled={set.isPending} onClick={() => setEditing(true)} className={button}>
        <span className="sr-only">Change {name}: </span>
        {text}
        {pencil}
      </button>
    )
  }
  return (
    <span className="flex min-w-0 items-center gap-2">
      <span className="sm:min-w-28">{shown}</span>
      <span className="shrink-0 rounded-sm bg-sunken px-1 font-mono text-[0.625rem] leading-4 text-muted uppercase">{type}</span>
    </span>
  )
}

function ValueBox({ name, value, onSave, onCancel }: { name: string; value: unknown; onSave: (value: unknown) => void; onCancel: () => void }) {
  const [text, setText] = useState(typeof value === 'string' || typeof value === 'number' ? String(value) : '')
  const press = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      // Not also the card or panel around it.
      event.stopPropagation()
      onCancel()
    } else if (event.key === 'Enter') {
      event.preventDefault()
      const number = Number(text)
      // A number stays one. Everything else is what was typed.
      onSave(typeof value === 'number' && text.trim() !== '' && Number.isFinite(number) ? number : text)
    }
  }
  return (
    <div className="max-w-96">
      <Input autoFocus autoComplete="off" autoCapitalize="off" aria-label={`New value of ${name}`} value={text} onValueChange={setText} onKeyDown={press} onBlur={onCancel} />
    </div>
  )
}

type Typed = 'text' | 'choice'

function NewProperty({ properties, onSet }: { properties: Properties; onSet: (key: string, value: unknown) => Promise<unknown> }) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setOpen(true)}>
        New property
      </Button>
      <Dialog open={open} onOpenChange={setOpen} title="Add new property">
        <NewPropertyForm taken={(key) => Object.hasOwn(properties, key)} onSet={onSet} onDone={() => setOpen(false)} />
      </Dialog>
    </>
  )
}

function NewPropertyForm({ taken, onSet, onDone }: { taken: (key: string) => boolean; onSet: (key: string, value: unknown) => Promise<unknown>; onDone: () => void }) {
  const [key, setKey] = useState('')
  const [type, setType] = useState<Typed>('text')
  const [text, setText] = useState('')
  const [choice, setChoice] = useState('true')
  const set = useMutation({
    mutationFn: (next: { key: string; value: unknown }) => onSet(next.key, next.value),
    onSuccess: () => {
      toast.success('Property added')
      onDone()
    },
  })
  return (
    <Form onSubmit={() => set.mutate({ key: key.trim(), value: type === 'text' ? readTyped(text) : readTyped(choice) })} error={set.error}>
      <TextField
        label="Key"
        autoFocus
        autoComplete="off"
        autoCapitalize="off"
        placeholder="try email, user_id, custom_property"
        value={key}
        onValueChange={setKey}
        required
        hint={taken(key.trim()) ? 'This property exists already. Saving changes it.' : undefined}
      />
      <RadioGroup
        label="Type of property"
        name="type"
        value={type}
        onChange={setType}
        options={[
          { value: 'text', label: 'Text or number' },
          { value: 'choice', label: 'Boolean or null' },
        ]}
      />
      {type === 'text' ? (
        <Field label="Value">
          <Input placeholder="try email@example.com, gold, 1" autoComplete="off" autoCapitalize="off" value={text} onValueChange={setText} />
        </Field>
      ) : (
        <RadioGroup
          label="Value"
          name="choice"
          value={choice}
          onChange={setChoice}
          options={[
            { value: 'true', label: 'True' },
            { value: 'false', label: 'False' },
            { value: 'null', label: 'Null' },
          ]}
        />
      )}
      <DialogActions>
        <Button onClick={onDone}>Cancel</Button>
        <Button type="submit" variant="primary" loading={set.isPending} disabled={key.trim() === ''}>
          Save
        </Button>
      </DialogActions>
    </Form>
  )
}
