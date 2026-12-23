/** What a property can be, for the box in which it is typed. */
export const KINDS = [
  { value: 'text', label: 'Text' },
  { value: 'number', label: 'Number' },
  { value: 'boolean', label: 'True or false' },
  { value: 'json', label: 'JSON' },
] as const
export type Kind = (typeof KINDS)[number]['value']

export function kindOf(value: unknown): Kind {
  if (typeof value === 'string') return 'text'
  if (typeof value === 'number') return 'number'
  return typeof value === 'boolean' ? 'boolean' : 'json'
}

export const toText = (value: unknown): string =>
  typeof value === 'string' ? value : (JSON.stringify(value) ?? '')

/** The value that was typed, or what is wrong with it. */
export function readValue(kind: Kind, text: string): { value: unknown } | { problem: string } {
  if (kind === 'text') return { value: text }
  if (kind === 'boolean') return { value: text === 'true' }
  if (kind === 'number') {
    const number = Number(text)
    return text.trim() !== '' && Number.isFinite(number) ? { value: number } : { problem: 'This is not a number.' }
  }
  try {
    return { value: JSON.parse(text) as unknown }
  } catch {
    return { problem: 'This is not valid JSON.' }
  }
}
