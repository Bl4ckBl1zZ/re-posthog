/** What is where in a text of SQL, without a grammar: it also has to work while somebody types. */

export interface Token {
  kind: 'space' | 'comment' | 'string' | 'name' | 'number' | 'placeholder' | 'sign'
  from: number
  to: number
  text: string
}

export interface Range {
  from: number
  to: number
}

/** The longest first. */
const SIGNS = ['=~*', '!~*', '::', '->', '<=', '>=', '<>', '!=', '==', '||', '??', '?.', '=~', '!~', '~*']

/** Quoted text from here on, or `null` if its end is missing. Both `\'` and `''` are a quote in it. */
function quoted(sql: string, start: number): number | null {
  const quote = sql[start]
  for (let at = start + 1; at < sql.length; at++) {
    if (sql[at] === '\\') at++
    else if (sql[at] === quote) {
      if (sql[at + 1] !== quote) return at + 1
      at++
    }
  }
  return null
}

const SPACE = /\s+/y
const LINE_COMMENT = /(?:--|\/\/|#(?!\d))[^\n]*/y
const NAME = /[\p{L}_$][\p{L}\p{N}_$]*/uy
const NUMBER = /0x[\da-f]+|(?:\d[\d_]*(?:\.\d+)?|\.\d+)(?:e[+-]?\d+)?/iy
/** `{variables.country}` and `{filters}` stay as they are written. */
const PLACEHOLDER = /\{[^{}'"`;]*\}/y

function match(pattern: RegExp, sql: string, at: number): number | null {
  pattern.lastIndex = at
  return pattern.test(sql) ? pattern.lastIndex : null
}

export function tokenize(sql: string): Token[] {
  const tokens: Token[] = []
  let at = 0
  while (at < sql.length) {
    const letter = sql[at]!
    let kind: Token['kind'] = 'sign'
    let to = at + 1
    const take = (found: Token['kind'], end: number | null) => {
      if (end === null) return false
      kind = found
      to = end
      return true
    }
    if (take('space', match(SPACE, sql, at))) {
      // Done.
    } else if (sql.startsWith('/*', at)) {
      const end = sql.indexOf('*/', at + 2)
      take('comment', end < 0 ? sql.length : end + 2)
    } else if (take('comment', match(LINE_COMMENT, sql, at))) {
      // Done.
    } else if (letter === "'" || letter === '"' || letter === '`') {
      // Without its end, a quote is only a sign, so that the rest of the text is still understood.
      take('string', quoted(sql, at))
    } else if ((letter === 'f' || letter === 'F') && sql[at + 1] === "'") {
      take('string', quoted(sql, at + 1))
    } else if (take('placeholder', match(PLACEHOLDER, sql, at))) {
      // Done.
    } else if (!take('name', match(NAME, sql, at)) && !take('number', match(NUMBER, sql, at))) {
      to = at + (SIGNS.find((sign) => sql.startsWith(sign, at))?.length ?? 1)
    }
    tokens.push({ kind, from: at, to, text: sql.slice(at, to) })
    at = to
  }
  return tokens
}

export const isCode = ({ kind }: Token) => kind !== 'space' && kind !== 'comment'
const opens = ({ kind, text }: Token) => kind === 'sign' && (text === '(' || text === '[' || text === '{')
const closes = ({ kind, text }: Token) => kind === 'sign' && (text === ')' || text === ']' || text === '}')

/** The statements between the `;`, without the space around them. Comments before one belong to it. */
export function statementsOf(sql: string): Range[] {
  const found: Range[] = []
  let depth = 0
  // Not narrowed to `null`, as `end` sets it too.
  let range = null as Range | null
  let hasCode = false
  const end = () => {
    if (range && hasCode) found.push(range)
    range = null
    hasCode = false
  }
  for (const token of tokenize(sql)) {
    if (opens(token)) depth++
    else if (closes(token)) depth = Math.max(0, depth - 1)
    if (token.text === ';' && token.kind === 'sign' && depth === 0) {
      end()
      continue
    }
    if (token.kind === 'space') continue
    range = { from: range?.from ?? token.from, to: token.to }
    hasCode ||= isCode(token)
  }
  end()
  return found
}

/** The text as an insight has it: without a `;` at its end, which is only for the editor. */
export function withoutEnd(sql: string): string {
  const [only, ...others] = statementsOf(sql)
  return only && others.length === 0 && sql.slice(only.to).includes(';') ? sql.slice(only.from, only.to) : sql
}

/** The statement at the cursor. Between two it is the one before, and before all it is the first. */
export function statementAt(sql: string, position: number): Range | null {
  const all = statementsOf(sql)
  return all.findLast(({ from }) => from <= position) ?? all[0] ?? null
}

const is = (token: Token | undefined, ...words: string[]) => token?.kind === 'name' && words.includes(token.text.toUpperCase())

/** The innermost `SELECT` around the cursor, in brackets or beside a `UNION`. Otherwise the statement at the cursor. */
export function selectAt(sql: string, position: number): Range | null {
  const statement = statementAt(sql, position)
  if (!statement) return null
  const code = tokenize(sql).filter((token) => isCode(token) && token.from >= statement.from && token.to <= statement.to)
  const isIn = ({ from, to }: Range) => from <= position && position <= to
  const rangeOf = (part: readonly Token[]): Range => ({ from: part[0]!.from, to: part.at(-1)!.to })
  // Open brackets with the place after them. The whole statement is around them all.
  const open = [0]
  let best = code
  const consider = (part: Token[]) => {
    if (!is(part[0], 'SELECT', 'WITH')) return
    const brackets = part === code ? statement : { from: part[0]!.from, to: part.at(-1)!.to }
    if (isIn(brackets) && part.length <= best.length) best = part
  }
  for (const [index, token] of code.entries()) {
    if (opens(token)) open.push(index + 1)
    else if (closes(token) && open.length > 1) consider(code.slice(open.pop(), index))
  }
  if (!is(best[0], 'SELECT')) return best === code ? statement : rangeOf(best)
  // The parts of a UNION, unless a WITH before them belongs to them all.
  let depth = 0
  let start = 0
  const parts: Token[][] = []
  for (const [index, token] of best.entries()) {
    if (opens(token)) depth++
    else if (closes(token)) depth--
    if (depth !== 0 || !is(token, 'UNION', 'INTERSECT', 'EXCEPT')) continue
    const next = is(best[index + 1], 'ALL', 'DISTINCT') ? index + 2 : index + 1
    if (!is(best[next], 'SELECT')) continue
    parts.push(best.slice(start, index))
    start = next
  }
  if (parts.length === 0) return best === code ? statement : rangeOf(best)
  parts.push(best.slice(start))
  const part = parts.find((one) => one.length > 0 && isIn(rangeOf(one)))
  return part ? rangeOf(part) : best === code ? statement : rangeOf(best)
}

/** The table, column or function at a place in the text, such as `events` or `person.properties`. */
export function wordAt(sql: string, position: number): (Range & { text: string }) | null {
  const token = tokenize(sql).find(({ kind, from, to }) => kind === 'name' && from <= position && position <= to)
  return token ? { from: token.from, to: token.to, text: token.text } : null
}
