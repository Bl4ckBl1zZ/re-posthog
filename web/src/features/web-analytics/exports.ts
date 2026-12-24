import { useEffect } from 'react'

import { cell, toCsv } from '@/charts/core/csv'
import { toast } from '@/components/toast'

import { zip } from './zip'

export type Value = string | number | null
/** What a tile shows, with its raw numbers. */
export interface TileTable {
  columns: string[]
  rows: Value[][]
}

export const csvOf = ({ columns, rows }: TileTable) => toCsv({ columns, rows: rows.map((row) => row.map((value) => cell(value))) })

/** One object for each row. */
export const jsonOf = ({ columns, rows }: TileTable) =>
  JSON.stringify(
    rows.map((row) => Object.fromEntries(columns.map((column, index) => [column, row[index] ?? null]))),
    null,
    2,
  )

/** What is on the page now, by the name of the tile. A table that is still loading is null. */
const shown = new Map<string, TileTable | null>()

/** Puts a tile into "Export all". */
export function useExported(title: string, table: TileTable | null) {
  useEffect(() => {
    shown.set(title, table)
    return () => void shown.delete(title)
  }, [title, table])
}

const slug = (title: string) =>
  title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '') || 'tile'

/** Two tiles can have the same name. */
export function fileNames(titles: readonly string[]): string[] {
  const seen = new Map<string, number>()
  return titles.map((title) => {
    const stem = slug(title)
    const count = (seen.get(stem) ?? 0) + 1
    seen.set(stem, count)
    return count === 1 ? `${stem}.csv` : `${stem}-${count}.csv`
  })
}

function save(blob: Blob, name: string) {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(blob)
  link.download = name
  link.click()
  // Some browsers read it only after the click.
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000)
}

/** Without the mark, Excel reads it in the character set of the machine. */
const MARK = '\ufeff'

export const saveTile = (title: string, table: TileTable) => save(new Blob([MARK, csvOf(table)], { type: 'text/csv;charset=utf-8' }), fileNames([title])[0]!)

export function exportAll() {
  const ready = [...shown].flatMap(([title, table]) => (table && table.rows.length > 0 ? [{ title, table }] : []))
  if (ready.length === 0) {
    toast.error('Nothing to export yet', 'Wait until the tiles have their numbers.')
    return
  }
  const names = fileNames(ready.map(({ title }) => title))
  save(zip(ready.map(({ table }, index) => ({ name: names[index]!, text: MARK + csvOf(table) }))), 'web-analytics-export.zip')
  const waiting = [...shown.values()].filter((table) => table === null).length
  if (waiting > 0) toast.error('Some tiles were left out', 'They were still loading, or nobody has scrolled to them.')
}
