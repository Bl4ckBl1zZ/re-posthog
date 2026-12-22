import { parseSearchWith, stringifySearchWith } from '@tanstack/react-router'

/**
 * Search parameters of pages. The router would read `person=12345678901234567890` as a number and
 * round it, so here only objects and lists are JSON. Use one function per key in `validateSearch`,
 * and return every key: the router keeps the unchecked value of a missing one.
 */
function parse(value: string): unknown {
  if (!/^[[{"]/.test(value)) throw new Error('This is plain text.')
  return JSON.parse(value)
}

export const parseSearch = parseSearchWith(parse)
export const stringifySearch = stringifySearchWith(JSON.stringify, parse)

/** Any text that is not empty. */
export function searchText(value: unknown): string | undefined {
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  return typeof value === 'string' && value !== '' ? value : undefined
}

export function searchNumber(value: unknown): number | undefined {
  const text = searchText(value)
  return text !== undefined && Number.isFinite(Number(text)) ? Number(text) : undefined
}

export function searchFlag(value: unknown): boolean | undefined {
  return value === true || value === 'true' ? true : value === false || value === 'false' ? false : undefined
}

/** One of a fixed set, such as a tab. */
export function searchOneOf<const Choice extends string>(value: unknown, choices: readonly Choice[]): Choice | undefined {
  return choices.find((choice) => choice === searchText(value))
}

/** A list or object. `check` makes sure that it is what the page expects. */
export function searchJson<Value>(value: unknown, check: (value: unknown) => value is Value): Value | undefined {
  return check(value) ? value : undefined
}
