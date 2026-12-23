import { cell, toCsv } from './csv'
import { download } from './png'

/** Lists and objects as JSON, everything else as it is. */
const toRaw = (value: unknown): string | number | null =>
  value === null || value === undefined ? null : typeof value === 'number' || typeof value === 'string' ? value : JSON.stringify(value)

export function saveCsv(title: string, columns: readonly string[], rows: readonly (readonly unknown[])[], caution: string | null = null) {
  const text = toCsv({ columns: [...columns], rows: rows.map((row) => row.map((value) => cell(toRaw(value)))) }, caution)
  // Without the mark, Excel reads it in the character set of the machine.
  download(new Blob(['\ufeff', text], { type: 'text/csv;charset=utf-8' }), title, 'csv')
}

export function saveJson(title: string, value: unknown) {
  download(new Blob([JSON.stringify(value, null, 2)], { type: 'application/json' }), title, 'json')
}
