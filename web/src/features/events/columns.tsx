import { ArrowDown, ArrowUp, Columns3, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { quoteName } from '@/features/sql/node'

import { codeOf, DEFAULT_COLUMNS, titleOf } from './explore'

const OTHERS = [
  { code: 'distinct_id', title: 'Distinct ID' },
  { code: 'person_id', title: 'Person ID' },
  { code: '$session_id', title: 'Session ID' },
  { code: 'uuid', title: 'UUID' },
]

interface ColumnsProps {
  teamId: number
  columns: readonly string[]
  onChange: (columns: string[]) => void
}

/** Chooses what the table of events shows, and in which order. */
export function ColumnsButton(props: ColumnsProps) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button icon={<Columns3 size={14} aria-hidden />} onClick={() => setOpen(true)}>
        Columns
      </Button>
      <Dialog open={open} onOpenChange={setOpen} title="Columns" description="The time is always the first one.">
        <ColumnsForm {...props} onDone={() => setOpen(false)} />
      </Dialog>
    </>
  )
}

function ColumnsForm({ teamId, columns: current, onChange, onDone }: ColumnsProps & { onDone: () => void }) {
  const [columns, setColumns] = useState([...current])
  const [expression, setExpression] = useState('')
  const has = (code: string) => columns.some((column) => codeOf(column) === code)
  const add = (column: string) => {
    if (codeOf(column) !== '' && !has(codeOf(column))) setColumns([...columns, column])
  }
  const move = (index: number, by: number) => {
    const column = columns[index]
    if (column !== undefined) setColumns(columns.toSpliced(index, 1).toSpliced(index + by, 0, column))
  }
  return (
    <div className="flex flex-col gap-4">
      <ul aria-label="Chosen columns" className="flex flex-col gap-1">
        {columns.map((column, index) => (
          <li key={column} className="flex items-center gap-1 rounded-md border border-line py-0.5 pr-1 pl-3">
            <span className="min-w-0 flex-1 truncate" title={codeOf(column)}>
              {titleOf(column)}
            </span>
            <IconButton size="sm" label={`Move ${titleOf(column)} up`} icon={<ArrowUp size={14} aria-hidden />} disabled={index === 0} onClick={() => move(index, -1)} />
            <IconButton size="sm" label={`Move ${titleOf(column)} down`} icon={<ArrowDown size={14} aria-hidden />} disabled={index === columns.length - 1} onClick={() => move(index, 1)} />
            <IconButton size="sm" label={`Remove ${titleOf(column)}`} icon={<X size={14} aria-hidden />} disabled={columns.length === 1} onClick={() => setColumns(columns.toSpliced(index, 1))} />
          </li>
        ))}
      </ul>
      <div>
        <div aria-hidden className="mb-1 font-medium">
          Add a property
        </div>
        <KeyPicker
          teamId={teamId}
          types={['event', 'person']}
          filter={null}
          label="Add a property"
          placeholder="Property of the event or person"
          onPick={({ type, key }) => add(`${type === 'person' ? 'person.' : ''}properties.${quoteName(key)}`)}
        />
      </div>
      <div className="flex flex-wrap gap-2">
        {OTHERS.filter(({ code }) => !has(code)).map(({ code, title }) => (
          <Button key={code} size="sm" onClick={() => add(`${code} -- ${title}`)}>
            Add {title}
          </Button>
        ))}
      </div>
      <form
        className="flex items-end gap-2"
        onSubmit={(event) => {
          event.preventDefault()
          add(expression.trim())
          setExpression('')
        }}
      >
        <div className="min-w-0 flex-1">
          <TextField label="Add an SQL expression" mono value={expression} onValueChange={setExpression} hint="For example upper(event) -- Loud name" />
        </div>
        <div className="pb-5">
          <Button type="submit" disabled={codeOf(expression) === ''}>
            Add
          </Button>
        </div>
      </form>
      <DialogActions>
        <Button onClick={() => setColumns([...DEFAULT_COLUMNS])}>Reset</Button>
        <Button
          variant="primary"
          onClick={() => {
            onChange(columns)
            onDone()
          }}
        >
          Show these columns
        </Button>
      </DialogActions>
    </div>
  )
}
