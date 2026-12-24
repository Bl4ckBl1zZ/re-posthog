import { cell, type TableData, toCsv } from './csv'
import { download } from './png'
import { toXlsx, XLSX_TYPE } from './xlsx'

/** Lists and objects as JSON, everything else as it is. */
const toRaw = (value: unknown): string | number | null =>
  value === null || value === undefined ? null : typeof value === 'number' || typeof value === 'string' ? value : JSON.stringify(value)

export function saveCsv(title: string, columns: readonly string[], rows: readonly (readonly unknown[])[], caution: string | null = null) {
  saveTable('csv', title, tableOf(columns, rows), caution)
}

export function saveXlsx(title: string, columns: readonly string[], rows: readonly (readonly unknown[])[], caution: string | null = null) {
  saveTable('xlsx', title, tableOf(columns, rows), caution)
}

const tableOf = (columns: readonly string[], rows: readonly (readonly unknown[])[]): TableData => ({
  columns: [...columns],
  rows: rows.map((row) => row.map((value) => cell(toRaw(value)))),
})

export function saveTable(format: 'csv' | 'xlsx', title: string, data: TableData, caution: string | null = null) {
  if (format === 'xlsx') return download(new Blob([toXlsx(data, caution)], { type: XLSX_TYPE }), title, 'xlsx')
  // Without the mark, Excel reads it in the character set of the machine.
  download(new Blob(['\ufeff', toCsv(data, caution)], { type: 'text/csv;charset=utf-8' }), title, 'csv')
}

export function saveJson(title: string, value: unknown) {
  download(new Blob([JSON.stringify(value, null, 2)], { type: 'application/json' }), title, 'json')
}
