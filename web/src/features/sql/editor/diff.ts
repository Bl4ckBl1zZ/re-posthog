export interface DiffLine {
  kind: 'same' | 'added' | 'removed'
  text: string
}

/** More than this is compared as a whole: it takes the product of both lengths. */
const MOST = 4_000_000

/** What changed from one text to another, line by line. */
export function diffLines(before: string, after: string): DiffLine[] {
  const [a, b] = [before.split('\n'), after.split('\n')]
  let start = 0
  while (start < a.length && start < b.length && a[start] === b[start]) start++
  let end = 0
  while (end < a.length - start && end < b.length - start && a.at(-1 - end) === b.at(-1 - end)) end++
  const [left, right] = [a.slice(start, a.length - end), b.slice(start, b.length - end)]
  const line = (kind: DiffLine['kind']) => (text: string): DiffLine => ({ kind, text })
  const middle: DiffLine[] = []
  if (left.length * right.length > MOST) middle.push(...left.map(line('removed')), ...right.map(line('added')))
  else {
    // The length of the longest common part from each place on.
    const width = right.length + 1
    const common = new Uint32Array((left.length + 1) * width)
    for (let i = left.length - 1; i >= 0; i--) {
      for (let j = right.length - 1; j >= 0; j--) {
        common[i * width + j] = left[i] === right[j] ? common[(i + 1) * width + j + 1]! + 1 : Math.max(common[(i + 1) * width + j]!, common[i * width + j + 1]!)
      }
    }
    let [i, j] = [0, 0]
    while (i < left.length || j < right.length) {
      if (i < left.length && j < right.length && left[i] === right[j]) {
        middle.push(line('same')(left[i]!))
        i++
        j++
      } else if (j >= right.length || (i < left.length && common[(i + 1) * width + j]! >= common[i * width + j + 1]!)) middle.push(line('removed')(left[i++]!))
      else middle.push(line('added')(right[j++]!))
    }
  }
  return [...a.slice(0, start).map(line('same')), ...middle, ...a.slice(a.length - end).map(line('same'))]
}
