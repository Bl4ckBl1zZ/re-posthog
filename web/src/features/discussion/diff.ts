export interface DiffLine {
  kind: 'same' | 'removed' | 'added'
  text: string
}

/** More than this are not compared line by line: the table for it grows with the square. */
const MOST_LINES = 600

export const toText = (value: unknown): string =>
  typeof value === 'string' ? value : (JSON.stringify(value ?? null, null, 2) ?? 'null')

/** What went and what came, as lines, by the longest common part. */
export function diffLines(before: string, after: string): DiffLine[] {
  const old = before.split('\n')
  const now = after.split('\n')
  const line = (kind: DiffLine['kind']) => (text: string) => ({ kind, text })
  if (old.length > MOST_LINES || now.length > MOST_LINES) return [...old.map(line('removed')), ...now.map(line('added'))]
  const width = now.length + 1
  /** Lines that are the same from here on, for each pair of places. */
  const common = new Uint16Array((old.length + 1) * width)
  const at = (i: number, j: number) => common[i * width + j] ?? 0
  for (let i = old.length - 1; i >= 0; i--) {
    for (let j = now.length - 1; j >= 0; j--) {
      common[i * width + j] = old[i] === now[j] ? at(i + 1, j + 1) + 1 : Math.max(at(i + 1, j), at(i, j + 1))
    }
  }
  const lines: DiffLine[] = []
  let i = 0
  let j = 0
  while (i < old.length || j < now.length) {
    if (i < old.length && j < now.length && old[i] === now[j]) {
      lines.push({ kind: 'same', text: old[i] ?? '' })
      i++
      j++
    } else if (i < old.length && (j >= now.length || at(i + 1, j) >= at(i, j + 1))) {
      lines.push({ kind: 'removed', text: old[i++] ?? '' })
    } else {
      lines.push({ kind: 'added', text: now[j++] ?? '' })
    }
  }
  return lines
}

export type DiffPart = DiffLine | { kind: 'hidden'; count: number }

/** Leaves out long runs of lines that are the same, except for some around each change. */
export function foldDiff(lines: readonly DiffLine[], around = 3): DiffPart[] {
  const isNear = lines.map(() => false)
  lines.forEach(({ kind }, index) => {
    if (kind === 'same') return
    for (let near = Math.max(0, index - around); near <= Math.min(lines.length - 1, index + around); near++) isNear[near] = true
  })
  const parts: DiffPart[] = []
  lines.forEach((line, index) => {
    if (isNear[index]) return void parts.push(line)
    const last = parts.at(-1)
    if (last?.kind === 'hidden') last.count++
    else parts.push({ kind: 'hidden', count: 1 })
  })
  return parts
}
