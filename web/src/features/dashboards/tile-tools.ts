import type { ChartExports } from '@/charts'
import { cell, type TableData, toCsv } from '@/charts/core/csv'
import { download, toPng } from '@/charts/core/png'
import { saveTable } from '@/charts/core/save-rows'
import { toast } from '@/components/toast'

import type { InsightAnswer } from './api'

/** What the menu of a tile can do with what it shows. */
export interface TileTools {
  name: string
  /** The whole tile. */
  element: () => HTMLElement | null
  /** `null` while there is nothing to save, and for charts without rows. */
  table: () => TableData | null
  refresh: () => void
  isRunning: boolean
}

export type TileExport = 'png' | 'csv' | 'xlsx' | 'copy png' | 'copy csv'

const isPlain = (value: unknown): value is string | number | null => value === null || typeof value === 'string' || typeof value === 'number'

/** The rows of SQL as a table, for results that no chart draws. */
export function rowsOf({ result, columns }: InsightAnswer): TableData | null {
  if (!Array.isArray(result) || result.length === 0) return null
  const rows = (result as unknown[]).map((row) => (Array.isArray(row) ? (row as unknown[]) : null))
  if (rows.some((row) => row === null)) return null
  const width = Math.max(...rows.map((row) => row!.length))
  return {
    columns: Array.from({ length: width }, (_, index) => columns?.[index] ?? `Column ${index + 1}`),
    rows: rows.map((row) => row!.map((value) => cell(value === undefined ? null : isPlain(value) ? value : JSON.stringify(value)))),
  }
}

export const tableOf = (chart: ChartExports | null, answer: InsightAnswer | null): TableData | null => chart?.table() ?? (answer && rowsOf(answer))

export async function exportTile({ name, element, table }: TileTools, as: TileExport): Promise<void> {
  try {
    if (as === 'png' || as === 'copy png') {
      const tile = element()
      if (!tile) return
      if (as === 'png') return download(await toPng(tile, name), name, 'png')
      // Given as a promise, since Safari forgets the click while the picture is made.
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': toPng(tile, name) })])
      return void toast.success('Copied as a picture')
    }
    const data = table()
    if (!data) return void toast.error('There is nothing to export yet', 'This tile has no rows, or is still being calculated.')
    if (as === 'copy csv') {
      await navigator.clipboard.writeText(toCsv(data))
      return void toast.success('Copied as CSV')
    }
    saveTable(as, name, data)
  } catch (error) {
    toast.error(as.startsWith('copy') ? 'This could not be copied' : 'This could not be exported', error instanceof Error ? error.message : undefined)
  }
}

/** All tiles in one picture. Those that are open, as they stand on the page. */
export async function exportDashboard(element: HTMLElement | null, name: string): Promise<void> {
  if (!element) return
  try {
    download(await toPng(element, name), name, 'png')
  } catch (error) {
    toast.error('This could not be exported', error instanceof Error ? error.message : undefined)
  }
}
