import { type EditorState, type Extension, StateEffect, StateField } from '@codemirror/state'
import { type Command, Decoration, type DecorationSet, EditorView, type KeyBinding, type Panel, showPanel } from '@codemirror/view'

/** Find and replace, as in the editor of VS Code. */

export interface Search {
  text: string
  replacement: string
  matchCase: boolean
  wholeWord: boolean
  isPattern: boolean
}

const NO_SEARCH: Search = { text: '', replacement: '', matchCase: false, wholeWord: false, isPattern: false }
/** More are not marked, and the count says "10,000+". */
const MOST = 10_000

/** `null` for a pattern with a mistake. */
function patternOf({ text, matchCase, wholeWord, isPattern }: Search): RegExp | null {
  const source = isPattern ? text : text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  try {
    return new RegExp(wholeWord ? `(?<![\\w$])(?:${source})(?![\\w$])` : source, matchCase ? 'gm' : 'gim')
  } catch {
    return null
  }
}

export interface Match {
  from: number
  to: number
}

export function matchesIn(document: string, search: Search): Match[] {
  const pattern = search.text === '' ? null : patternOf(search)
  const found: Match[] = []
  if (!pattern) return found
  for (const match of document.matchAll(pattern)) {
    // A pattern such as `a*` also finds nothing at all.
    if (match[0] !== '') found.push({ from: match.index, to: match.index + match[0].length })
    if (found.length >= MOST) break
  }
  return found
}

/** What is written in place of a match: `$1` is the first group of a pattern. */
export function replacementFor(matched: string, search: Search): string {
  if (!search.isPattern) return search.replacement
  const pattern = patternOf({ ...search, wholeWord: false })
  return pattern ? matched.replace(new RegExp(pattern.source, pattern.flags.replace('g', '')), search.replacement) : search.replacement
}

interface Find {
  isOpen: boolean
  hasReplace: boolean
  search: Search
  matches: Match[]
  marks: DecorationSet
}

const setFind = StateEffect.define<Partial<Pick<Find, 'isOpen' | 'hasReplace' | 'search'>>>()
const mark = Decoration.mark({ class: 'cm-found' })

const findField: StateField<Find> = StateField.define<Find>({
  create: () => ({ isOpen: false, hasReplace: false, search: NO_SEARCH, matches: [], marks: Decoration.none }),
  update(value, transaction) {
    let next = value
    for (const effect of transaction.effects) if (effect.is(setFind)) next = { ...next, ...effect.value }
    if (next === value && !(transaction.docChanged && value.isOpen)) return value
    const matches = next.isOpen ? matchesIn(transaction.state.doc.toString(), next.search) : []
    return { ...next, matches, marks: Decoration.set(matches.map(({ from, to }) => mark.range(from, to))) }
  },
  provide: (field) => [EditorView.decorations.from(field, ({ marks }) => marks), showPanel.from(field, ({ isOpen }) => (isOpen ? panel : null))],
})

const selected = (state: EditorState) => state.selection.main

const step =
  (forward: boolean): Command =>
  (view) => {
    const { matches, isOpen } = view.state.field(findField)
    if (!isOpen || matches.length === 0) return isOpen
    const { from, to } = selected(view.state)
    // Past the end it goes on at the beginning.
    const next = forward ? (matches.find((match) => match.from >= to) ?? matches[0]!) : (matches.findLast((match) => match.to <= from) ?? matches.at(-1)!)
    view.dispatch({ selection: { anchor: next.from, head: next.to }, effects: EditorView.scrollIntoView(next.from, { y: 'nearest', yMargin: 40 }) })
    return true
  }

const open =
  (hasReplace: boolean): Command =>
  (view) => {
    const { isOpen, hasReplace: had, search } = view.state.field(findField)
    const { from, to } = selected(view.state)
    const text = view.state.sliceDoc(from, to)
    const isWord = text !== '' && !text.includes('\n')
    view.dispatch({ effects: setFind.of({ isOpen: true, hasReplace: hasReplace || (isOpen && had), search: isWord ? { ...search, text } : search }) })
    const input = view.dom.querySelector<HTMLInputElement>('.cm-find input')
    if (input && isWord) input.value = text
    input?.focus()
    input?.select()
    return true
  }
export const openFind = open(false)
export const openReplace = open(true)

const close: Command = (view) => {
  if (!view.state.field(findField).isOpen) return false
  view.dispatch({ effects: setFind.of({ isOpen: false }) })
  view.focus()
  return true
}

const replaceOne: Command = (view) => {
  if (view.state.readOnly) return false
  const { matches, search } = view.state.field(findField)
  const { from, to } = selected(view.state)
  const match = matches.find((one) => one.from === from && one.to === to)
  if (match) {
    const insert = replacementFor(view.state.sliceDoc(from, to), search)
    view.dispatch({ changes: { from, to, insert }, selection: { anchor: from + insert.length } })
  }
  return step(true)(view)
}

const replaceAll: Command = (view) => {
  if (view.state.readOnly) return false
  const { search } = view.state.field(findField)
  const matches = matchesIn(view.state.doc.toString(), search)
  if (matches.length > 0) view.dispatch({ changes: matches.map(({ from, to }) => ({ from, to, insert: replacementFor(view.state.sliceDoc(from, to), search) })) })
  return true
}

function panel(view: EditorView): Panel {
  const make = <Name extends keyof HTMLElementTagNameMap>(name: Name, attributes: Record<string, string>, text = '') => {
    const element = document.createElement(name)
    for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value)
    element.textContent = text
    return element
  }
  const now = () => view.state.field(findField)
  const change = (search: Partial<Search>) => view.dispatch({ effects: setFind.of({ search: { ...now().search, ...search } }) })
  const button = (label: string, text: string, run: Command) => {
    const element = make('button', { type: 'button', title: label })
    // What is drawn is a sign for the eyes, such as `ab`.
    element.append(make('span', { 'aria-hidden': 'true' }, text), make('span', { class: 'sr-only' }, label))
    element.addEventListener('click', () => run(view))
    return element
  }
  const toggle = (key: 'matchCase' | 'wholeWord' | 'isPattern', label: string, text: string) => {
    const element = button(label, text, () => {
      change({ [key]: !now().search[key] })
      return true
    })
    return { key, element }
  }
  const dom = make('div', { class: 'cm-find', role: 'search', 'aria-label': 'Find and replace' })
  const text = make('input', { type: 'text', 'aria-label': 'Find', placeholder: 'Find', autocomplete: 'off', spellcheck: 'false' })
  const replacement = make('input', { type: 'text', 'aria-label': 'Replace', placeholder: 'Replace', autocomplete: 'off', spellcheck: 'false' })
  text.value = now().search.text
  replacement.value = now().search.replacement
  text.addEventListener('input', () => change({ text: text.value }))
  replacement.addEventListener('input', () => change({ replacement: replacement.value }))
  const toggles = [toggle('matchCase', 'Match case', 'Aa'), toggle('wholeWord', 'Match whole word', 'ab'), toggle('isPattern', 'Use regular expression', '.*')]
  const count = make('span', { class: 'cm-find-count', role: 'status' })
  const more = button('Toggle replace', '⌄', () => {
    view.dispatch({ effects: setFind.of({ hasReplace: !now().hasReplace }) })
    return true
  })
  const [first, second] = [make('div', {}), make('div', {})]
  first.append(more, text, ...toggles.map(({ element }) => element), count, button('Previous match', '↑', step(false)), button('Next match', '↓', step(true)), button('Close', '×', close))
  second.append(replacement, button('Replace one', 'Replace', replaceOne), button('Replace all', 'All', replaceAll))
  dom.append(first, second)
  dom.addEventListener('keydown', (event) => {
    const run = event.key === 'Escape' ? close : event.key === 'Enter' && event.target === text ? step(!event.shiftKey) : event.key === 'Enter' && event.target === replacement ? replaceOne : null
    if (!run) return
    event.preventDefault()
    // Otherwise a dialog around the editor would close too.
    event.stopPropagation()
    run(view)
  })
  const show = () => {
    const { matches, hasReplace, search } = now()
    const { from, to } = selected(view.state)
    const at = matches.findIndex((match) => match.from === from && match.to === to)
    count.textContent = search.text === '' ? '' : matches.length === 0 ? 'No results' : `${at < 0 ? '?' : at + 1} of ${matches.length}${matches.length >= MOST ? '+' : ''}`
    second.hidden = !hasReplace
    more.setAttribute('aria-expanded', String(hasReplace))
    for (const { key, element } of toggles) element.setAttribute('aria-pressed', String(search[key]))
  }
  show()
  return { dom, top: true, mount: () => text.select(), update: show }
}

export const findKeys: KeyBinding[] = [
  { key: 'Mod-f', run: openFind, preventDefault: true },
  { key: 'Ctrl-h', mac: 'Cmd-Alt-f', run: openReplace, preventDefault: true },
  { key: 'F3', run: step(true), shift: step(false), preventDefault: true },
  { key: 'Escape', run: close },
]

export const find: Extension = [
  findField,
  EditorView.theme({
    '.cm-found': { backgroundColor: 'var(--color-warning-soft)', outline: '1px solid var(--color-warning)' },
    '.cm-panels': { backgroundColor: 'var(--color-raised)', color: 'var(--color-text)' },
    '.cm-panels-top': { borderBottom: '1px solid var(--color-line)' },
    '.cm-find': { padding: '4px 8px', fontFamily: 'var(--font-sans)' },
    '.cm-find > div': { display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: '4px', padding: '2px 0' },
    '.cm-find > div[hidden]': { display: 'none' },
    '.cm-find input': { height: '1.625rem', width: '13rem', padding: '0 0.5rem', border: '1px solid var(--color-control)', borderRadius: 'var(--radius-sm)', backgroundColor: 'var(--color-surface)' },
    '.cm-find button': { minWidth: '1.625rem', height: '1.625rem', padding: '0 0.375rem', borderRadius: 'var(--radius-sm)', color: 'var(--color-muted)' },
    '.cm-find button:hover': { backgroundColor: 'var(--color-sunken)', color: 'var(--color-text)' },
    '.cm-find button[aria-pressed=true]': { backgroundColor: 'var(--color-accent-soft)', color: 'var(--color-accent)' },
    '.cm-find-count': { minWidth: '5rem', color: 'var(--color-muted)', fontSize: '0.75rem' },
  }),
]
