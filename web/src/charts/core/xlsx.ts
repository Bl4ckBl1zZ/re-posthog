import type { TableData } from './csv'
import { xmlSafe } from './png'

/** A file for Excel, made without a library: a ZIP that is not compressed, with one sheet in it. */
export function toXlsx(data: TableData, caution: string | null = null): Uint8Array<ArrayBuffer> {
  const rows: (string | number | null)[][] = [data.columns, ...data.rows.map((row) => row.map(({ raw }) => raw))]
  if (caution !== null) rows.push([caution])
  // No more fit into a sheet.
  const sheet = rows.slice(0, 1_048_576).map((row, index) => `<row r="${index + 1}">${row.slice(0, 16_384).map((value, column) => cellXml(value, `${letters(column)}${index + 1}`, index === 0)).join('')}</row>`)
  const text = new TextEncoder()
  const files: [name: string, xml: string][] = [
    ['[Content_Types].xml', `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>`],
    ['_rels/.rels', `<Relationships xmlns="${PACKAGE}"><Relationship Id="rId1" Type="${OFFICE}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
    ['xl/workbook.xml', `<workbook xmlns="${MAIN}" xmlns:r="${OFFICE}"><sheets><sheet name="Results" sheetId="1" r:id="rId1"/></sheets></workbook>`],
    ['xl/_rels/workbook.xml.rels', `<Relationships xmlns="${PACKAGE}"><Relationship Id="rId1" Type="${OFFICE}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${OFFICE}/styles" Target="styles.xml"/></Relationships>`],
    // Style 1 is bold, for the head.
    ['xl/styles.xml', `<styleSheet xmlns="${MAIN}"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf fontId="0"/><xf fontId="1" applyFont="1"/></cellXfs></styleSheet>`],
    ['xl/worksheets/sheet1.xml', `<worksheet xmlns="${MAIN}"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetData>${sheet.join('')}</sheetData></worksheet>`],
  ]
  return zip(files.map(([name, xml]) => ({ name: text.encode(name), data: text.encode(`<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n${xml}`) })))
}

export const XLSX_TYPE = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'

const MAIN = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
const PACKAGE = 'http://schemas.openxmlformats.org/package/2006/relationships'
const OFFICE = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
/** Excel calls a file broken when a cell has more. */
const LONGEST = 32_767

function cellXml(value: string | number | null, at: string, isHead: boolean): string {
  if (value === null || (typeof value === 'number' && !Number.isFinite(value))) return ''
  const style = isHead ? ' s="1"' : ''
  if (typeof value === 'number') return `<c r="${at}"${style}><v>${value}</v></c>`
  // Text stays text, so nothing in it can run as a formula.
  return `<c r="${at}"${style} t="inlineStr"><is><t xml:space="preserve">${escape(value.slice(0, LONGEST))}</t></is></c>`
}

const escape = (text: string) => xmlSafe(text).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')

/** A to Z, then AA. */
function letters(column: number): string {
  let name = ''
  for (let rest = column + 1; rest > 0; rest = Math.floor((rest - 1) / 26)) name = String.fromCharCode(65 + ((rest - 1) % 26)) + name
  return name
}

const CRC = Uint32Array.from({ length: 256 }, (_, start) => {
  let value = start
  for (let bit = 0; bit < 8; bit++) value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1
  return value
})

function crc32(data: Uint8Array): number {
  let value = 0xffffffff
  for (const byte of data) value = CRC[(value ^ byte) & 0xff]! ^ (value >>> 8)
  return (value ^ 0xffffffff) >>> 0
}

function zip(files: { name: Uint8Array; data: Uint8Array }[]): Uint8Array<ArrayBuffer> {
  const parts: Uint8Array[] = []
  const index: Uint8Array[] = []
  let at = 0
  const add = (to: Uint8Array[], part: Uint8Array) => {
    to.push(part)
    return part.length
  }
  for (const { name, data } of files) {
    // Version, names in UTF-8, not compressed, 1 January 1980, checksum, both sizes, length of the name.
    const facts: [2 | 4, number][] = [[2, 20], [2, 0x800], [2, 0], [2, 0], [2, 0x21], [4, crc32(data)], [4, data.length], [4, data.length], [2, name.length], [2, 0]]
    add(index, record([[4, 0x02014b50], [2, 20], ...facts, [2, 0], [2, 0], [2, 0], [4, 0], [4, at]]))
    add(index, name)
    at += add(parts, record([[4, 0x04034b50], ...facts])) + add(parts, name) + add(parts, data)
  }
  const size = index.reduce((sum, { length }) => sum + length, 0)
  const end = record([[4, 0x06054b50], [2, 0], [2, 0], [2, files.length], [2, files.length], [4, size], [4, at], [2, 0]])
  const all = [...parts, ...index, end]
  const file = new Uint8Array(all.reduce((sum, { length }) => sum + length, 0))
  let place = 0
  for (const part of all) {
    file.set(part, place)
    place += part.length
  }
  return file
}

function record(fields: [bytes: 2 | 4, value: number][]): Uint8Array {
  const view = new DataView(new ArrayBuffer(fields.reduce((sum, [bytes]) => sum + bytes, 0)))
  let at = 0
  for (const [bytes, value] of fields) {
    if (bytes === 2) view.setUint16(at, value, true)
    else view.setUint32(at, value, true)
    at += bytes
  }
  return new Uint8Array(view.buffer)
}
