import { ClipboardCopy, Download, FileSpreadsheet, ListChecks, TableProperties } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { explainQueryError } from '@/api/query'
import { cell, toCsv } from '@/charts/core/csv'
import { saveCsv, saveJson, saveXlsx } from '@/charts/core/save-rows'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Menu, type MenuEntry, MenuItems } from '@/components/menu'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { formatNumber } from '@/lib/format'

import { toText } from './explore'

export interface ExportedRows {
  rows: unknown[][]
  /** There are more than were fetched. */
  hasMore: boolean
}

interface ExportMenuProps {
  /** Of the file. */
  title: string
  columns: readonly string[]
  titleOf: (column: string) => string
  /** What is in the list now, a value for each column. */
  loaded: readonly unknown[][] | undefined
  /** Fetches the rows of the list again, with these columns. */
  fetchRows: (columns: readonly string[], signal: AbortSignal) => Promise<ExportedRows>
  /** Columns with everything that a row has. */
  all: readonly string[]
  /** Takes a row of `all` apart, into names and values. */
  toObject?: (row: unknown[]) => Record<string, unknown>
  extra?: readonly MenuEntry[]
}

type Format = 'csv' | 'xlsx' | 'json'
type CopyFormat = 'csv' | 'json' | 'excel'

/** Objects as text, everything else as it is. */
const flat = (row: readonly unknown[]) => row.map((value) => (typeof value === 'number' ? value : toText(value)))
const noBreaks = (value: unknown) => toText(value).replace(/[\t\r\n]+/g, ' ')

/** Text that a spreadsheet or an editor takes. */
export function toCopied(format: CopyFormat, titles: readonly string[] | null, rows: readonly (readonly unknown[])[], names: readonly string[]): string {
  if (format === 'json') {
    return JSON.stringify(rows.map((row) => Object.fromEntries(names.map((name, index) => [name, row[index] ?? null]))), null, 2)
  }
  if (format === 'excel') {
    // A formula from somebody else's data must not run, as in the files.
    const safe = (value: unknown) => (typeof value === 'number' ? String(value) : /^[=+\-@]/.test(noBreaks(value)) ? `'${noBreaks(value)}` : noBreaks(value))
    return [...(titles ? [titles.map(noBreaks)] : []), ...rows.map((row) => row.map(safe))].map((row) => row.join('\t')).join('\n')
  }
  const lines = toCsv({ columns: [...(titles ?? names)], rows: rows.map((row) => flat(row).map((value) => cell(value))) })
  return titles ? lines : lines.split('\r\n').slice(1).join('\r\n')
}

/** Files with the rows of a table, or the rows in the clipboard. */
export function ExportMenu({ title, columns, titleOf, loaded, fetchRows, all, toObject, extra = [] }: ExportMenuProps) {
  const [isRunning, setRunning] = useState(false)
  const [isChoosing, setChoosing] = useState(false)
  const abort = useRef<AbortController>(undefined)
  useEffect(() => () => abort.current?.abort(), [])

  const start = async (format: Format, wanted: readonly string[], isAll = false) => {
    const controller = new AbortController()
    abort.current = controller
    setRunning(true)
    try {
      const { rows, hasMore } = await fetchRows(wanted, controller.signal)
      const usual = wanted.map(titleOf)
      const objects = rows.map((row) => (isAll && toObject ? toObject(row) : Object.fromEntries(usual.map((name, index) => [name, row[index]]))))
      const titles = isAll && toObject ? [...new Set(objects.flatMap((row) => Object.keys(row)))] : usual
      const values = isAll && toObject ? objects.map((row) => titles.map((name) => row[name])) : rows
      if (format === 'csv') saveCsv(title, titles, values.map(flat))
      else if (format === 'xlsx') saveXlsx(title, titles, values.map(flat))
      else saveJson(title, objects)
      if (hasMore) toast.success(`The first ${formatNumber(rows.length)} rows`, 'For the others, narrow the list down, for example with a shorter time range.')
    } catch (error) {
      if (!controller.signal.aborted) toast.error('Could not export', explainQueryError(error as Error).detail)
    }
    if (abort.current === controller) setRunning(false)
  }
  const copy = async (format: CopyFormat, rows: readonly (readonly unknown[])[], wanted: readonly string[], hasTitles = true) => {
    const titles = wanted.map(titleOf)
    try {
      await copyText(toCopied(format, hasTitles ? titles : null, rows, titles))
      toast.success('Copied to clipboard', `${formatNumber(rows.length)} rows of the list`)
    } catch {
      toast.error('Could not copy', 'The browser did not allow it.')
    }
  }
  const nothing = loaded === undefined || loaded.length === 0 ? 'There are no rows.' : undefined
  const files = (wanted: readonly string[], isAll: boolean): MenuEntry[] => [
    { label: 'CSV', onSelect: () => void start('csv', wanted, isAll) },
    { label: 'XLSX', onSelect: () => void start('xlsx', wanted, isAll) },
    isAll && { label: 'JSON', onSelect: () => void start('json', wanted, isAll) },
  ]
  const entries: MenuEntry[] = [
    { label: 'Export selected columns…', icon: <ListChecks size={14} aria-hidden />, onSelect: () => setChoosing(true) },
    { label: 'Export current columns', icon: <FileSpreadsheet size={14} aria-hidden />, items: files(columns, false) },
    { label: 'Export all columns', icon: <TableProperties size={14} aria-hidden />, items: files(all, true) },
    {
      label: 'Copy to clipboard',
      icon: <ClipboardCopy size={14} aria-hidden />,
      separator: true,
      ...(nothing === undefined
        ? {
            items: [
              { label: 'CSV', onSelect: () => void copy('csv', loaded ?? [], columns) },
              { label: 'JSON', onSelect: () => void copy('json', loaded ?? [], columns) },
              { label: 'Excel', onSelect: () => void copy('excel', loaded ?? [], columns) },
            ],
          }
        : { disabledReason: nothing }),
    },
    ...extra,
  ]
  return (
    <>
      {isRunning ? (
        <Button
          onClick={() => {
            abort.current?.abort()
            setRunning(false)
          }}
        >
          Stop export
        </Button>
      ) : (
        <Menu align="end" trigger={<Button icon={<Download size={14} aria-hidden />}>Export</Button>}>
          <MenuItems items={entries} />
        </Menu>
      )}
      <Dialog open={isChoosing} onOpenChange={setChoosing} size="sm" title="Export selected columns">
        <Chooser
          columns={columns}
          titleOf={titleOf}
          onExport={(format, wanted) => {
            setChoosing(false)
            void start(format, wanted)
          }}
          onCopy={(wanted, hasTitles) => {
            setChoosing(false)
            const places = wanted.map((column) => columns.indexOf(column))
            void copy('excel', (loaded ?? []).map((row) => places.map((place) => row[place])), wanted, hasTitles)
          }}
        />
      </Dialog>
    </>
  )
}

interface ChooserProps {
  columns: readonly string[]
  titleOf: (column: string) => string
  onExport: (format: Format, columns: string[]) => void
  onCopy: (columns: string[], hasTitles: boolean) => void
}

function Chooser({ columns, titleOf, onExport, onCopy }: ChooserProps) {
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set(columns))
  const [hasTitles, setTitles] = useState(true)
  const wanted = columns.filter((column) => chosen.has(column))
  const reason = wanted.length === 0 ? 'Select at least one column' : undefined
  return (
    <div className="flex flex-col gap-4">
      <div className="flex max-h-80 flex-col gap-2 overflow-y-auto">
        {columns.map((column) => (
          <Checkbox
            key={column}
            label={titleOf(column)}
            checked={chosen.has(column)}
            onChange={(on) => {
              const next = new Set(chosen)
              if (on) next.add(column)
              else next.delete(column)
              setChosen(next)
            }}
          />
        ))}
      </div>
      <div className="border-t border-line pt-3">
        <Checkbox label="Include column names when copying" checked={hasTitles} onChange={setTitles} />
      </div>
      <DialogActions>
        <Button disabledReason={reason} onClick={() => onExport('csv', wanted)}>
          Download CSV
        </Button>
        <Button disabledReason={reason} onClick={() => onExport('xlsx', wanted)}>
          Download XLSX
        </Button>
        <Button variant="primary" disabledReason={reason} onClick={() => onCopy(wanted, hasTitles)}>
          Copy to clipboard
        </Button>
      </DialogActions>
    </div>
  )
}
