export const toText = (value: unknown): string =>
  typeof value === 'string' ? value : (JSON.stringify(value) ?? '')

const WORDS: ReadonlyMap<string, boolean | null> = new Map([
  ['true', true],
  ['false', false],
  ['null', null],
])

/** What someone means by the text of a new property: `5` is a number, `true` a switch, `{"a":1}` an object. */
export function readTyped(text: string): unknown {
  const trimmed = text.trim()
  if (trimmed === '') return text
  const choice = WORDS.get(trimmed.toLowerCase())
  if (choice !== undefined) return choice
  // Ids can be longer than a number can say, and `007` is a name.
  const number = Number(trimmed)
  if (Number.isFinite(number) && String(number) === trimmed) return number
  if (/^[[{]/.test(trimmed)) {
    try {
      return JSON.parse(trimmed) as unknown
    } catch {
      // Then it is a text that looks like it.
    }
  }
  return text
}
