export interface TableCell {
  text: string
  /** Unformatted, for CSV. */
  raw: string | number | null
}

export interface TableData {
  columns: string[]
  /** The first cell of a row is its heading. */
  rows: TableCell[][]
}

export function cell(raw: string | number | null, text?: string): TableCell {
  return { raw, text: text ?? (raw === null ? '–' : String(raw)) }
}

function field(value: string | number | null): string {
  if (value === null) return ''
  if (typeof value === 'number') return Number.isFinite(value) ? String(value) : ''
  // Event names and properties come from anyone. A spreadsheet runs text that
  // starts with one of these as a formula, also behind spaces.
  const safe = /^\s*[=+\-@]|^[\t\r\n]/.test(value) ? `'${value}` : value
  return /[",\r\n]/.test(safe) ? `"${safe.replaceAll('"', '""')}"` : safe
}

/** `caution` is a last line of its own. */
export function toCsv({ columns, rows }: TableData, caution: string | null = null): string {
  return [columns.map(field), ...rows.map((row) => row.map(({ raw }) => field(raw))), ...(caution === null ? [] : [[field(caution)]])]
    .map((fields) => fields.join(','))
    .join('\r\n')
}

/** Reads the CSV of our own server, with its titles as the first row. Takes back the mark that keeps formulas from running. */
export function parseCsv(text: string): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  // A field in quotes, or one without, and what ends it.
  const pattern = /(?:"((?:[^"]|"")*)"|([^",\r\n]*))(,|\r\n|\n|$)/y
  const source = text.replace(/^\ufeff/, '')
  while (pattern.lastIndex < source.length) {
    const match = pattern.exec(source)
    if (!match) throw new Error('This is not CSV')
    row.push((match[1]?.replaceAll('""', '"') ?? match[2] ?? '').replace(/^'(?=\s*[=+\-@]|[\t\r\n])/, ''))
    if (match[3] !== ',') {
      rows.push(row)
      row = []
    } else if (pattern.lastIndex === source.length) row.push('')
  }
  if (row.length > 0) rows.push(row)
  return rows
}
