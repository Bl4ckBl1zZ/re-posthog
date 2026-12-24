import { isCode, type Token, tokenize } from './statements'

const MAX_LENGTH = 100_000
/** What is in brackets stays in its line up to this length. */
const INLINE = 50
const STEP = '    '

const CLAUSES = ['SELECT DISTINCT', 'SELECT', 'WITH', 'FROM', 'PREWHERE', 'WHERE', 'GROUP BY', 'HAVING', 'PARTITION BY', 'ORDER BY', 'LIMIT', 'SETTINGS']
/** These are also words inside of functions, such as `trim(BOTH ' ' FROM name)`. */
const ONLY_IN_SELECT = ['FROM', 'LIMIT', 'WITH', 'SETTINGS']
const NO_CLAUSE_AFTER_WITH = ['TOTALS', 'TIES', 'CUBE', 'ROLLUP', 'FILL']
const SETS = /^(UNION|INTERSECT|EXCEPT)( (ALL|DISTINCT))?$/
const JOIN_WORDS = ['GLOBAL', 'INNER', 'LEFT', 'RIGHT', 'FULL', 'CROSS', 'OUTER', 'SEMI', 'ANTI', 'ANY', 'ALL', 'ASOF', 'ARRAY']
/** Between these and a bracket there is a space. After other names it is a call. */
const KEYWORDS = new Set('SELECT DISTINCT FROM WHERE PREWHERE HAVING BY LIMIT OFFSET AND OR NOT IN AS ON USING JOIN OVER CASE WHEN THEN ELSE END LIKE ILIKE BETWEEN IS WITH UNION EXCEPT INTERSECT GLOBAL INTERVAL COHORT XOR SETTINGS'.split(' '))

interface Frame {
  /** Of its clauses. What is in a clause is one step further in. */
  indent: number
  body: number
  isInline: boolean
  hasSelect: boolean
  clause: string
  opened: '(' | 'CASE' | ''
}

/** Whether `<a href="...">` may be in it, where spaces mean something. */
const hasTags = (sql: string) => /<\/?[a-z][\w-]*[^<>]*\/?>/i.test(sql.replace(/'(?:\\.|''|[^'\\])*'/g, "''")) && /<\/|\/>/.test(sql)

/**
 * The same SQL with one thing on each line. `null` where that is not certain to mean the same: the
 * result has to be made of the same words and signs.
 */
export function formatSql(sql: string): string | null {
  if (sql.length > MAX_LENGTH || hasTags(sql)) return null
  const tokens = tokenize(sql)
  const result = print(tokens, sql)
  const plain = (all: readonly Token[]) => all.filter(({ kind }) => kind !== 'space').map(({ text }) => text.trimEnd())
  const [before, after] = [plain(tokens), plain(tokenize(result))]
  return before.length === after.length && before.every((text, index) => text === after[index]) ? result : null
}

function print(all: readonly Token[], sql: string): string {
  const tokens = all.filter(({ kind }) => kind !== 'space')
  const word = (index: number) => (tokens[index]?.kind === 'name' ? tokens[index].text.toUpperCase() : '')
  const isSign = (index: number, text: string) => tokens[index]?.kind === 'sign' && tokens[index].text === text
  const isTouching = (index: number) => tokens[index - 1]?.to === tokens[index]?.from
  const isName = (index: number) => isSign(index - 1, '.') || isSign(index - 1, '?.')

  /** How many tokens from here are a clause, and which. */
  const clauseAt = (index: number, hasSelect: boolean): [name: string, length: number] | null => {
    if (isName(index)) return null
    const name = CLAUSES.find((clause) => clause.split(' ').every((part, offset) => word(index + offset) === part))
    if (!name || (ONLY_IN_SELECT.includes(name) && !hasSelect)) return null
    if (name === 'WITH' && NO_CLAUSE_AFTER_WITH.includes(word(index + 1))) return null
    if (name === 'SETTINGS' && !isSign(index + 2, '=')) return null
    return [name, name.split(' ').length]
  }
  const setAt = (index: number): number => {
    const long = `${word(index)} ${word(index + 1)}`
    const length = SETS.test(long) ? 2 : SETS.test(word(index)) ? 1 : 0
    // `* EXCEPT (a, b)` leaves out columns.
    return length > 0 && !isName(index) && (word(index + length) === 'SELECT' || (word(index) !== 'EXCEPT' && isSign(index + length, '('))) ? length : 0
  }
  const joinAt = (index: number): number => {
    let end = index
    while (JOIN_WORDS.includes(word(end))) end++
    return word(end) === 'JOIN' && !isName(index) ? end - index + 1 : 0
  }
  const startsQuery = (index: number) => {
    let first = index
    while (tokens[first]?.kind === 'comment') first++
    return word(first) === 'SELECT' || word(first) === 'WITH'
  }
  const closing = (open: number): number => {
    let depth = 0
    for (let index = open; index < tokens.length; index++) {
      if (isSign(index, '(')) depth++
      else if (isSign(index, ')') && --depth === 0) return index
    }
    return -1
  }
  const fits = (open: number): boolean => {
    const end = closing(open)
    if (end < 0) return false
    let length = 0
    for (let index = open + 1; index < end; index++) {
      const { kind, text } = tokens[index]!
      if (kind === 'comment' || text.includes('\n') || word(index) === 'CASE') return false
      if (clauseAt(index, startsQuery(open + 1)) || setAt(index) > 0) return false
      length += text.length + (isTouching(index) || text === ',' ? 0 : 1)
      if (length > INLINE) return false
    }
    return true
  }

  let out = ''
  const top = (): Frame => ({ indent: 0, body: 0, isInline: false, hasSelect: true, clause: '', opened: '' })
  let frames: Frame[] = [top()]
  const now = () => frames.at(-1)!
  /** The number of steps for the next word, if it begins a line. */
  let line: number | null = 0
  let isBetween = false
  const newLine = (steps: number) => {
    line = steps
  }
  const write = (text: string, hasSpace: boolean) => {
    if (line !== null) {
      out += `${out === '' || out.endsWith('\n') ? '' : '\n'}${STEP.repeat(line)}`
      line = null
    } else if (hasSpace) out += ' '
    out += text
  }
  const hasSpaceBefore = (index: number): boolean => {
    const { text, kind } = tokens[index]!
    const before = tokens[index - 1]
    if (!before) return false
    const touching = isTouching(index)
    if (before.kind === 'sign' && ['(', '[', '{', '.', '?.', '::'].includes(before.text)) return false
    if (kind === 'sign' && [')', ']', '}', ',', ';', '.', '?.', '::'].includes(text)) return false
    if (kind === 'number' && text.startsWith('.')) return !touching
    if (kind === 'sign' && (text === '(' || text === '[')) return before.kind === 'name' && KEYWORDS.has(before.text.toUpperCase()) && !isName(index - 1) ? true : !touching
    // A sign of a number, as in `-1`, and `!` or `@` of whatever comes.
    const isPrefix = before.kind === 'sign' && ['-', '+', '!', '@', '$'].includes(before.text)
    if (isPrefix && touching) {
      const earlier = tokens[index - 2]
      const hasLeft = earlier && isCode(earlier) && (earlier.kind !== 'sign' || [')', ']', '}'].includes(earlier.text)) && !(earlier.kind === 'name' && KEYWORDS.has(earlier.text.toUpperCase()))
      return !!hasLeft
    }
    return true
  }
  const phrase = (index: number, length: number) => {
    for (let offset = 0; offset < length; offset++) write(tokens[index + offset]!.text, offset > 0 || hasSpaceBefore(index))
  }

  for (let index = 0; index < tokens.length; index++) {
    const token = tokens[index]!
    const frame = now()
    if (token.kind === 'comment') {
      const isAlone = index === 0 || sql.slice(tokens[index - 1]!.to, token.from).includes('\n')
      if (isAlone && line === null) newLine(frame.body)
      write(token.text.trimEnd(), true)
      // What follows would be a part of the comment.
      if (!token.text.startsWith('/*') || isAlone) newLine(frame.body)
      continue
    }
    if (isSign(index, ';')) {
      line = null
      out = out.trimEnd()
      // Behind a comment it would be one too.
      const isAfterLine = tokens[index - 1]?.kind === 'comment' && !tokens[index - 1]!.text.startsWith('/*')
      out += isAfterLine ? '\n;' : ';'
      if (index < tokens.length - 1) out += '\n\n'
      frames = [top()]
      isBetween = false
      line = 0
      continue
    }
    if (!frame.isInline) {
      const clause = clauseAt(index, frame.hasSelect || startsQuery(index))
      const inside = clause ? 0 : setAt(index)
      if (clause) {
        const [name, length] = clause
        newLine(frame.indent)
        phrase(index, length)
        Object.assign(frame, { clause: name, body: frame.indent + 1, hasSelect: frame.hasSelect || name.startsWith('SELECT') || name === 'WITH' })
        newLine(frame.body)
        index += length - 1
        continue
      }
      if (inside > 0) {
        newLine(frame.indent)
        phrase(index, inside)
        Object.assign(frame, { body: frame.indent, clause: '' })
        newLine(frame.indent)
        index += inside - 1
        continue
      }
      const join = joinAt(index)
      if (join > 0) {
        newLine(frame.body)
        phrase(index, join)
        index += join - 1
        continue
      }
    }
    const upper = isName(index) ? '' : word(index)
    if (upper === 'CASE') {
      write(token.text, hasSpaceBefore(index))
      frames.push({ ...frame, indent: frame.body + 1, body: frame.body + 1, isInline: false, hasSelect: false, clause: '', opened: 'CASE' })
      continue
    }
    if (frame.opened === 'CASE' && ['WHEN', 'ELSE', 'END'].includes(upper)) {
      if (upper === 'END') frames.pop()
      newLine(now().body)
      write(token.text, true)
      continue
    }
    if (upper === 'BETWEEN') isBetween = true
    if ((upper === 'AND' || upper === 'OR' || upper === 'XOR') && !frame.isInline) {
      if (upper === 'AND' && isBetween) isBetween = false
      else if (frame.opened !== 'CASE') newLine(frame.body)
    } else if (upper === 'AND') isBetween = false
    if (isSign(index, ')') && frames.length > 1) {
      while (now().opened === 'CASE' && frames.length > 2) frames.pop()
      const { isInline } = frames.pop()!
      if (!isInline) newLine(now().body)
      write(token.text, false)
      continue
    }
    write(token.text, hasSpaceBefore(index))
    if (isSign(index, '(')) {
      const isInline = frame.isInline || isSign(index + 1, ')') || fits(index)
      const indent = isInline ? frame.body : frame.body + 1
      frames.push({ indent, body: indent, isInline, hasSelect: !isInline && startsQuery(index + 1), clause: '', opened: '(' })
      if (!isInline) newLine(indent)
    } else if (isSign(index, ',') && !frame.isInline && frame.clause !== 'LIMIT' && frame.opened !== 'CASE') newLine(frame.body)
  }
  return out.trimEnd()
}
