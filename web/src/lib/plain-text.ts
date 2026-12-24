/** Any value as text. Lists and objects are JSON, so that nobody reads "[object Object]". Nothing is an empty text. */
export function plainText(value: unknown): string {
  if (typeof value === 'string') return value
  if (value === null || value === undefined) return ''
  if (typeof value === 'object') return JSON.stringify(value)
  return `${value as number | bigint | boolean}`
}
