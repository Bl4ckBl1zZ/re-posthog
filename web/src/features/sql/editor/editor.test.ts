import { expect, test } from 'vitest'

import { diffLines } from './diff'
import { formatSql } from './format'
import { selectAt, statementAt, statementsOf, tokenize } from './statements'

const cut = (sql: string, range: { from: number; to: number } | null) => range && sql.slice(range.from, range.to)
/** `|` is the cursor. */
const at = (find: typeof statementAt, text: string) => {
  const position = text.indexOf('|')
  const sql = text.replace('|', '')
  return cut(sql, find(sql, position))
}

test('all of a text is in its tokens', () => {
  const sql = "SELECT f'a{b}', `x``y`, 1.5e3, a.1 /* c */ -- d\nFROM t # e\nWHERE x != {variables.y} // z"
  expect(tokenize(sql).map(({ text }) => text).join('')).toBe(sql)
  expect(tokenize(sql).filter(({ kind }) => kind === 'comment')).toHaveLength(4)
  expect(tokenize(sql).find(({ kind }) => kind === 'placeholder')?.text).toBe('{variables.y}')
})

test('statements end at a semicolon that is code', () => {
  const sql = "SELECT ';' ; -- one;\nSELECT 'it''s; \\'' /* ; */;\n;\n-- only a comment"
  expect(statementsOf(sql).map((range) => cut(sql, range))).toEqual(["SELECT ';'", "-- one;\nSELECT 'it''s; \\'' /* ; */"])
  expect(statementsOf('')).toEqual([])
  // Without its end, a quote does not take the rest of the text.
  expect(statementsOf("SELECT 'a; SELECT 2")).toHaveLength(2)
})

test('the statement at the cursor', () => {
  expect(at(statementAt, 'SELECT 1; SEL|ECT 2; SELECT 3')).toBe('SELECT 2')
  expect(at(statementAt, 'SELECT 1;| SELECT 2')).toBe('SELECT 1')
  expect(at(statementAt, '|\n\nSELECT 1; SELECT 2')).toBe('SELECT 1')
  expect(at(statementAt, 'SELECT 1; SELECT 2;\n\n|')).toBe('SELECT 2')
  expect(at(statementAt, ' | ')).toBeNull()
})

test('the inner SELECT at the cursor', () => {
  expect(at(selectAt, 'SELECT a FROM (SELECT b FROM |c) WHERE d')).toBe('SELECT b FROM c')
  expect(at(selectAt, 'SELECT a FROM (SELECT b FROM c) WHERE |d')).toBe('SELECT a FROM (SELECT b FROM c) WHERE d')
  expect(at(selectAt, 'SELECT a FROM (SELECT count(|b) FROM c)')).toBe('SELECT count(b) FROM c')
  expect(at(selectAt, 'SELECT 1; WITH x AS (SELECT |2) SELECT 3')).toBe('SELECT 2')
  expect(at(selectAt, 'SELECT 1 UNION ALL SELECT |2')).toBe('SELECT 2')
  expect(at(selectAt, 'SELECT * EXCEPT (a) FROM |b')).toBe('SELECT * EXCEPT (a) FROM b')
})

test('writes one thing on each line', () => {
  const sql = "select event, count() as total from events e left join persons p on e.person_id = p.id where a = 1 and b between 2 and 3 or c in ('x', 'y') group by event order by total desc limit 3"
  expect(formatSql(sql)).toBe(
    [
      'select',
      '    event,',
      '    count() as total',
      'from',
      '    events e',
      '    left join persons p on e.person_id = p.id',
      'where',
      '    a = 1',
      '    and b between 2 and 3',
      "    or c in ('x', 'y')",
      'group by',
      '    event',
      'order by',
      '    total desc',
      'limit',
      '    3',
    ].join('\n'),
  )
})

test('inner queries, choices and comments', () => {
  expect(formatSql('WITH a AS (SELECT 1) SELECT CASE WHEN x THEN -1 ELSE 2 END FROM a -- why\nWHERE {filters}; SELECT 2')).toBe(
    [
      'WITH',
      '    a AS (',
      '        SELECT',
      '            1',
      '    )',
      'SELECT',
      '    CASE',
      '        WHEN x THEN -1',
      '        ELSE 2',
      '    END',
      'FROM',
      '    a -- why',
      'WHERE',
      '    {filters};',
      '',
      'SELECT',
      '    2',
    ].join('\n'),
  )
})

test('a text in order stays as it is, and one with tags too', () => {
  for (const sql of [
    "SELECT properties.$browser, x -> x + 1, a[1], b::Int FROM events WHERE person.properties.email ilike '%@x.com' AND -a > - 1",
    'SELECT trim(BOTH a FROM b), sum(x) OVER (PARTITION BY y ORDER BY z) FROM t ARRAY JOIN u SETTINGS a = 1',
    'SELECT 1 UNION ALL SELECT 2 -- end',
    'SELECT (((',
  ]) {
    const once = formatSql(sql)
    expect(once, sql).not.toBeNull()
    expect(formatSql(once ?? ''), sql).toBe(once)
  }
  expect(formatSql("SELECT <a href='x'>two  spaces</a>")).toBeNull()
  expect(formatSql('')).toBe('')
})

test('what changed between two texts', () => {
  const short = (before: string, after: string) => diffLines(before, after).map(({ kind, text }) => `${{ same: ' ', added: '+', removed: '-' }[kind]}${text}`)
  expect(short('a\nb\nc', 'a\nx\nc\nd')).toEqual([' a', '-b', '+x', ' c', '+d'])
  expect(short('a', 'a')).toEqual([' a'])
})
