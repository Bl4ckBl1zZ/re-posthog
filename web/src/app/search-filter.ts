import type { SearchFilter } from './api'
import { KINDS, kindOf, typeOf } from './kinds'

/** What was typed, taken apart: `is:flag -createdBy:me in:"Growth" checkout`. */
export interface Typed {
  /** The words that are no filter. */
  text: string
  filter: SearchFilter
  /** Whether there is anything besides plain words. */
  hasFilter: boolean
}

type Key = 'is' | 'createdby' | 'in' | 'name'
const NAMES: Record<Key, string> = { is: 'is:', createdby: 'createdBy:', in: 'in:', name: 'name:' }
/** `is:` and others are found in any case, and with the names that PostHog had before. */
const KEYS: Record<string, Key> = { is: 'is', type: 'is', createdby: 'createdby', user: 'createdby', by: 'createdby', in: 'in', folder: 'in', name: 'name' }

/** Persons, groups and pages are no objects of the server's search. */
const OTHERS: Record<string, string> = { person: 'person', persons: 'person', user: 'person', group: 'group', groups: 'group', page: 'page', setting: 'page' }
/** The kind that `is:` names. Also in the plural, and with spaces or dashes. */
export function typedKind(value: string): string {
  const name = value.toLowerCase().replaceAll(/[\s-]+/g, '_')
  const known = kindOf(name) ?? KINDS.find(({ one, many }) => [one, many].some((text) => text.toLowerCase().replaceAll(' ', '_') === name))
  return known?.type ?? OTHERS[name] ?? typeOf(name)
}

const TOKEN = /(-?)(?:([A-Za-z]+):)?(?:"([^"]*)"?|(\S+))/g

export function readTyped(typed: string): Typed {
  const words: string[] = []
  const without: string[] = []
  const found: Record<string, string[]> = {}
  const add = (key: string, value: string) => (found[key] ??= []).push(value)
  // A word before a colon that is no filter belongs to the text, such as `https://…`.
  for (const [all, minus = '', name, quoted, plain = ''] of typed.matchAll(TOKEN)) {
    const key = name === undefined ? undefined : KEYS[name.toLowerCase()]
    const value = (quoted ?? plain).trim()
    if (key === undefined) {
      // A filter that is only begun.
      if (name === undefined && value.endsWith(':') && KEYS[value.slice(0, -1).toLowerCase()]) continue
      if (minus && value !== '' && name === undefined) without.push(value)
      else words.push(name === undefined ? value || all : all)
    } else if (value !== '') add(minus + key, key === 'is' ? typedKind(value) : value)
  }
  const list = (key: string) => found[key]?.join(',')
  const text = words.join(' ').trim()
  const filter: SearchFilter = {
    q: text,
    ...(without.length > 0 && { not_q: without.join(' ') }),
    entities: list('is'),
    not_entities: list('-is'),
    created_by: list('createdby'),
    not_created_by: list('-createdby'),
    folder: found.in?.at(-1),
    not_folder: found['-in']?.at(-1),
    name: found.name?.join(' '),
    not_name: found['-name']?.join(' '),
  }
  return { text, filter, hasFilter: without.length > 0 || Object.keys(found).length > 0 }
}

/** Whether `is:` lets this kind through. For what the server's search does not know. */
export function allows({ filter }: Typed, type: string): boolean {
  const wanted = filter.entities?.split(',')
  return (!wanted || wanted.includes(type)) && !filter.not_entities?.split(',').includes(type)
}

export interface Suggestion {
  /** What it completes to, such as `is:dashboard`. */
  text: string
  hint: string
  /** The whole box after it. */
  typed: string
}

const quote = (value: string) => (/\s/.test(value) ? `"${value}"` : value)

/** Ways to go on with the last word. `folders` are the paths of all folders, `people` the names of colleagues. */
export function suggest(typed: string, folders: readonly string[], people: readonly string[]): Suggestion[] {
  const [, before = '', minus = '', last = ''] = /^((?:.*\s)?)(-?)((?:[A-Za-z]+:)?(?:"[^"]*|[^\s"]*))$/s.exec(typed) ?? []
  const make = (text: string, hint: string, isWhole = true): Suggestion => ({
    text: minus + text,
    hint: minus ? `Without: ${hint}` : hint,
    typed: `${before}${minus}${text}${isWhole ? ' ' : ''}`,
  })
  const colon = last.indexOf(':')
  if (colon === -1) {
    if (last.length < 2 && minus === '') return []
    const hints: [Key, string][] = [
      ['is', 'one kind of thing'],
      ['createdby', 'made by somebody'],
      ['in', 'in a folder'],
      ['name', 'only in the name'],
    ]
    const word = last.toLowerCase()
    const kinds = KINDS.filter(({ one }) => word.length > 2 && one.toLowerCase().startsWith(word))
    return [
      ...hints.filter(([key]) => NAMES[key].toLowerCase().startsWith(word)).map(([key, hint]) => make(NAMES[key], hint, false)),
      ...kinds.map((kind) => make(`is:${kind.aliases?.[0] ?? kind.type}`, `only ${kind.many.toLowerCase()}`)),
    ]
  }
  const key = KEYS[last.slice(0, colon).toLowerCase()]
  const value = last.slice(colon + 1).replace(/^"/, '').toLowerCase()
  const fitting = (names: readonly string[]) => names.filter((name) => name.toLowerCase().includes(value) && name.toLowerCase() !== value).slice(0, 8)
  if (key === 'is') {
    const kinds = KINDS.map(({ type, aliases, many }) => ({ short: aliases?.[0] ?? type, many }))
    const all = [...kinds, { short: 'person', many: 'Persons' }, { short: 'group', many: 'Groups' }, { short: 'page', many: 'Pages and settings' }]
    return all
      .filter(({ short, many }) => `${short} ${many}`.toLowerCase().includes(value) && short !== value)
      .map(({ short, many }) => make(`is:${short}`, `only ${many.toLowerCase()}`))
  }
  if (key === 'createdby') return fitting(['me', ...people]).map((name) => make(`createdBy:${quote(name)}`, name === 'me' ? 'made by you' : `made by ${name}`))
  if (key === 'in') return fitting(folders).map((path) => make(`in:${quote(path)}`, 'in this folder'))
  return []
}

/** The same search for one kind only, for "See all". */
export const onlyKind = (typed: string, type: string) => {
  const without = typed.replaceAll(/(^|\s)(?:is|type):(?:"[^"]*"?|\S+)/gi, ' ').replaceAll(/\s+/g, ' ').trim()
  return `is:${kindOf(type)?.aliases?.[0] ?? type} ${without}`.trimEnd()
}
