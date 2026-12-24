import { expect, test } from 'vitest'

import { COPIES, copyOf, toExcel, toObjects } from './copy'

const table = { columns: ['name', 'n'], rows: [['a|b', 1], ['=1+1', null], ['x\ty', { deep: true }]] }

test('copies in four forms', () => {
  expect(COPIES.CSV(table).split('\r\n')).toEqual(['name,n', 'a|b,1', "'=1+1,", 'x\ty,"{""deep"":true}"'])
  expect(COPIES.Excel(table).split('\n')).toEqual(['name\tn', 'a|b\t1', "'=1+1\t", '"x\ty"\t"{""deep"":true}"'])
  expect(COPIES.Markdown(table).split('\n').slice(0, 3)).toEqual(['| name | n |', '| --- | --- |', '| a\\|b | 1 |'])
  expect(JSON.parse(COPIES.JSON(table))).toEqual([{ name: 'a|b', n: 1 }, { name: '=1+1', n: null }, { name: 'x\ty', n: { deep: true } }])
  expect([copyOf(null), copyOf(1.5), copyOf(['a'])]).toEqual(['null', '1.5', '["a"]'])
})

test('columns with the same name do not hide each other', () => {
  expect(toObjects({ columns: ['a', 'a'], rows: [[1, 2]] })).toEqual([{ a: 1, a_2: 2 }])
})

test('an Excel file has its sheet, and text is no formula', () => {
  const bytes = toExcel(table)
  expect([...bytes.slice(0, 4)]).toEqual([0x50, 0x4b, 3, 4])
  // The end says how many files there are.
  expect(new DataView(bytes.buffer).getUint16(bytes.length - 12, true)).toBe(5)
  const text = new TextDecoder().decode(bytes)
  expect(text).toContain('<c t="inlineStr"><is><t xml:space="preserve">=1+1</t></is></c>')
  expect(text).toContain('<c><v>1</v></c>')
})
