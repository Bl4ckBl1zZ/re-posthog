import { cell, toCsv } from '@/charts/core/csv'
import { download } from '@/charts/core/png'

type Table = { columns: readonly string[]; rows: readonly (readonly unknown[])[] }

/** Lists and objects as JSON, everything else as it is. */
const toRaw = (value: unknown): string | number | null =>
  value === null || value === undefined ? null : typeof value === 'number' || typeof value === 'string' ? value : JSON.stringify(value)

/** What a cell gives when it is copied alone. */
export const copyOf = (value: unknown): string => String(toRaw(value) ?? 'null')

/** By name, and by name and number where two columns have the same one. */
export function toObjects({ columns, rows }: Table): Record<string, unknown>[] {
  const seen = new Map<string, number>()
  const names = columns.map((name) => {
    const count = (seen.get(name) ?? 0) + 1
    seen.set(name, count)
    return count === 1 ? name : `${name}_${count}`
  })
  return rows.map((row) => Object.fromEntries(names.map((name, index) => [name, row[index] ?? null])))
}

/** Divided by tabs, which a spreadsheet puts into its cells. */
function toTabs({ columns, rows }: Table): string {
  const field = (value: string | number | null) => {
    if (value === null) return ''
    if (typeof value === 'number') return String(value)
    // Names and properties come from anyone, and a spreadsheet would run these as formulas.
    const safe = /^\s*[=+\-@]/.test(value) ? `'${value}` : value
    return /["\t\r\n]/.test(safe) ? `"${safe.replaceAll('"', '""')}"` : safe
  }
  return [columns.map(field), ...rows.map((row) => columns.map((_, index) => field(toRaw(row[index]))))].map((fields) => fields.join('\t')).join('\n')
}

function toMarkdown({ columns, rows }: Table): string {
  const field = (value: string | number | null) => String(value ?? '').replaceAll('\\', '\\\\').replaceAll('|', '\\|').replace(/\r?\n/g, ' ')
  const line = (fields: string[]) => `| ${fields.join(' | ')} |`
  return [line(columns.map(field)), line(columns.map(() => '---')), ...rows.map((row) => line(columns.map((_, index) => field(toRaw(row[index])))))].join('\n')
}

export const COPIES = {
  CSV: (table: Table) => toCsv({ columns: [...table.columns], rows: table.rows.map((row) => row.map((value) => cell(toRaw(value)))) }),
  JSON: (table: Table) => JSON.stringify(toObjects(table), null, 2),
  Excel: toTabs,
  Markdown: toMarkdown,
}
export type CopyFormat = keyof typeof COPIES

// --- Excel files ---------------------------------------------------------------------------

const TABLE = Uint32Array.from({ length: 256 }, (_, index) => {
  let value = index
  for (let bit = 0; bit < 8; bit++) value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1
  return value >>> 0
})
function checksum(bytes: Uint8Array): number {
  let value = 0xffffffff
  for (const byte of bytes) value = TABLE[(value ^ byte) & 255]! ^ (value >>> 8)
  return (value ^ 0xffffffff) >>> 0
}

/** A ZIP archive that does not compress. */
function toZip(files: readonly (readonly [name: string, text: string])[]): Uint8Array<ArrayBuffer> {
  const encoder = new TextEncoder()
  const parts: Uint8Array[] = []
  const index: Uint8Array[] = []
  let offset = 0
  const numbers = (...fields: [size: 2 | 4, value: number][]) => {
    const view = new DataView(new ArrayBuffer(fields.reduce((sum, [size]) => sum + size, 0)))
    let at = 0
    for (const [size, value] of fields) {
      if (size === 2) view.setUint16(at, value, true)
      else view.setUint32(at, value, true)
      at += size
    }
    return new Uint8Array(view.buffer)
  }
  for (const [name, text] of files) {
    const [title, bytes] = [encoder.encode(name), encoder.encode(text)]
    // Version, flags (names in UTF-8), no compression, time, date (1980-01-01).
    const common: [2 | 4, number][] = [[2, 20], [2, 0x800], [2, 0], [2, 0], [2, 33], [4, checksum(bytes)], [4, bytes.length], [4, bytes.length], [2, title.length], [2, 0]]
    parts.push(numbers([4, 0x04034b50], ...common), title, bytes)
    index.push(numbers([4, 0x02014b50], [2, 20], ...common, [2, 0], [2, 0], [2, 0], [4, 0], [4, offset]), title)
    offset += 30 + title.length + bytes.length
  }
  const size = index.reduce((sum, { length }) => sum + length, 0)
  const all = [...parts, ...index, numbers([4, 0x06054b50], [2, 0], [2, 0], [2, files.length], [2, files.length], [4, size], [4, offset], [2, 0])]
  const result = new Uint8Array(all.reduce((sum, { length }) => sum + length, 0))
  let at = 0
  for (const part of all) {
    result.set(part, at)
    at += part.length
  }
  return result
}

/** Characters that XML cannot have at all are left out. */
// eslint-disable-next-line no-control-regex
const escapeXml = (text: string) => text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ufffe\uffff]/g, '').replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;')

const HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
const OFFICE = 'http://schemas.openxmlformats.org'
const RELATIONS = `${OFFICE}/officeDocument/2006/relationships`
/** Excel takes no more in one cell. */
const MAX_CELL = 32_767

/** A workbook with one sheet. Text is stored as text, so that nothing in it runs as a formula. */
export function toExcel({ columns, rows }: Table): Uint8Array<ArrayBuffer> {
  const one = (value: string | number | null) => {
    if (value === null) return '<c/>'
    if (typeof value === 'number' && Number.isFinite(value)) return `<c><v>${value}</v></c>`
    return `<c t="inlineStr"><is><t xml:space="preserve">${escapeXml(String(value).slice(0, MAX_CELL))}</t></is></c>`
  }
  const lines = [columns, ...rows].map((row) => `<row>${columns.map((_, index) => one(toRaw(row[index]))).join('')}</row>`)
  const relations = (id: string, type: string, target: string) => `${HEAD}<Relationships xmlns="${OFFICE}/package/2006/relationships"><Relationship Id="${id}" Type="${RELATIONS}/${type}" Target="${target}"/></Relationships>`
  const main = `${OFFICE}/spreadsheetml/2006/main`
  return toZip([
    [
      '[Content_Types].xml',
      `${HEAD}<Types xmlns="${OFFICE}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>`,
    ],
    ['_rels/.rels', relations('rId1', 'officeDocument', 'xl/workbook.xml')],
    ['xl/workbook.xml', `${HEAD}<workbook xmlns="${main}" xmlns:r="${RELATIONS}"><sheets><sheet name="Results" sheetId="1" r:id="rId1"/></sheets></workbook>`],
    ['xl/_rels/workbook.xml.rels', relations('rId1', 'worksheet', 'worksheets/sheet1.xml')],
    ['xl/worksheets/sheet1.xml', `${HEAD}<worksheet xmlns="${main}"><sheetData>${lines.join('')}</sheetData></worksheet>`],
  ])
}

export function saveExcel(title: string, table: Table) {
  download(new Blob([toExcel(table)], { type: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet' }), title, 'xlsx')
}
