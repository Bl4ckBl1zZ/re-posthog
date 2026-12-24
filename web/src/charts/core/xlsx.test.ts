import { expect, test } from 'vitest'
import { cell, parseCsv, toCsv } from './csv'
import { toXlsx } from './xlsx'

const table = { columns: ['Name', 'Value'], rows: [[cell('=1+1 & <b>'), cell(5, '5 persons')], [cell(null), cell(0.25, '25%')]] }

test('a file for Excel is a ZIP with every part in its index', () => {
  const file = toXlsx(table)
  const view = new DataView(file.buffer)
  expect(view.getUint32(0, true)).toBe(0x04034b50)
  const end = file.length - 22
  expect(view.getUint32(end, true)).toBe(0x06054b50)
  expect(view.getUint16(end + 10, true)).toBe(6)
  let at = view.getUint32(end + 16, true)
  for (let part = 0; part < 6; part++) {
    expect(view.getUint32(at, true)).toBe(0x02014b50)
    // Each entry leads to the start of its part.
    expect(view.getUint32(view.getUint32(at + 42, true), true)).toBe(0x04034b50)
    at += 46 + view.getUint16(at + 28, true)
  }
  expect(at).toBe(end)
})

test('numbers are numbers, and text is never a formula', () => {
  const text = new TextDecoder().decode(toXlsx(table, 'Be careful'))
  expect(text).toContain('<c r="B2"><v>5</v></c>')
  expect(text).toContain('<c r="B3"><v>0.25</v></c>')
  expect(text).toContain('t="inlineStr"><is><t xml:space="preserve">=1+1 &amp; &lt;b&gt;</t>')
  expect(text).not.toContain('<f>')
  expect(text).toContain('Be careful')
})

test('columns after Z have two letters', () => {
  const columns = Array.from({ length: 28 }, (_, index) => `c${index}`)
  const text = new TextDecoder().decode(toXlsx({ columns, rows: [] }))
  expect(text).toContain('r="Z1"')
  expect(text).toContain('r="AB1"')
})

test('a CSV of the server is read back as it was', () => {
  const rows = [['a,b', 'say "x"', ''], ['two\nlines', '=1+1', 'end'], ['', '', '']]
  const text = toCsv({ columns: ['A', 'B', 'C'], rows: rows.map((row) => row.map((value) => cell(value))) })
  expect(parseCsv(text)).toEqual([['A', 'B', 'C'], ...rows])
  expect(parseCsv(`${text}\r\n`)).toHaveLength(4)
  expect(parseCsv('')).toEqual([])
})
