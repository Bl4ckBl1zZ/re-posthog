import { acceptCompletion, autocompletion, closeBrackets, type CompletionSource, completionKeymap } from '@codemirror/autocomplete'
import { defaultKeymap, history, historyKeymap, indentLess, indentMore, selectAll, toggleComment } from '@codemirror/commands'
import { sql } from '@codemirror/lang-sql'
import { bracketMatching, HighlightStyle, indentUnit, syntaxHighlighting } from '@codemirror/language'
import { EditorSelection, EditorState, type Range as MarkRange, StateEffect, StateField } from '@codemirror/state'
import { type Command, Decoration, type DecorationSet, drawSelection, EditorView, hoverTooltip, keymap, lineNumbers, placeholder, rectangularSelection } from '@codemirror/view'
import { tags } from '@lezer/highlight'
import { type Ref, useEffect, useImperativeHandle, useRef } from 'react'

import { find, findKeys, openFind, openReplace } from './find'
import { formatSql } from './format'
import { type Range, selectAt, statementAt, statementsOf, wordAt } from './statements'

export interface Problem extends Range {
  message: string
}

/** What is known about a word under the pointer. */
export interface Help {
  title: string
  about: string
  rows: { name: string; type: string }[]
  /** How many are not in `rows`. */
  more: number
}

export interface SqlEditorHandle {
  /** Writes at the cursor, over what is selected, and goes on typing there. */
  insert: (text: string) => void
  select: (from: number, to?: number) => void
  selection: () => Range & { head: number }
  /** Runs what Ctrl+Enter runs. */
  run: () => void
  runInner: () => void
  format: () => void
  find: () => void
  replace: () => void
  toggleComment: () => void
  selectAll: () => void
  focus: () => void
}

export interface SqlEditorProps {
  value: string
  onChange: (value: string) => void
  /** With the part of the text that is to run. */
  onRun: (range: Range) => void
  onCursor: (position: number) => void
  complete: CompletionSource
  help: (word: string) => Help | null
  problem: Problem | null
  onFormatFailed: () => void
  /** A right click, or F1. */
  onMenu: (place: { x: number; y: number }) => void
  ref?: Ref<SqlEditorHandle>
}

const setMarks = StateEffect.define<{ problem: Problem | null }>()

/** The mistake, which moves with the text around it. */
const problemField = StateField.define<{ marks: DecorationSet; message: string }>({
  create: () => ({ marks: Decoration.none, message: '' }),
  update(value, transaction) {
    let next = transaction.docChanged ? { ...value, marks: value.marks.map(transaction.changes) } : value
    for (const effect of transaction.effects) {
      if (!effect.is(setMarks)) continue
      const { length } = transaction.state.doc
      const { from: start, to: end, message } = effect.value.problem ?? { from: 0, to: 0, message: '' }
      // A mistake at the end of the text has no letters to underline: take the last one.
      const to = Math.min(Math.max(end, start + 1), length)
      const from = Math.min(start, to - 1)
      const mark = Decoration.mark({ class: 'cm-problem', attributes: { 'aria-invalid': 'true' } })
      next = { marks: end > 0 && length > 0 ? Decoration.set([mark.range(from, to)]) : Decoration.none, message }
    }
    return next
  },
  provide: (field) => EditorView.decorations.from(field, ({ marks }) => marks),
})

/** Lines of the statement at the cursor, when there are several. */
const activeLine = Decoration.line({ class: 'cm-active-statement' })
const statementMarks = EditorView.decorations.compute(['doc', 'selection'], (state) => {
  const text = state.doc.toString()
  if (!text.includes(';') || statementsOf(text).length < 2) return Decoration.none
  const range = statementAt(text, state.selection.main.head)
  if (!range) return Decoration.none
  const marks: MarkRange<Decoration>[] = []
  const last = state.doc.lineAt(range.to).number
  for (let line = state.doc.lineAt(range.from).number; line <= last; line++) marks.push(activeLine.range(state.doc.line(line).from))
  return Decoration.set(marks)
})

/** The part that runs lights up for a moment. */
const setFlash = StateEffect.define<Range | null>()
const flashField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, transaction) {
    let next = value.map(transaction.changes)
    for (const effect of transaction.effects) {
      if (effect.is(setFlash)) next = effect.value && effect.value.to > effect.value.from ? Decoration.set([Decoration.mark({ class: 'cm-flash' }).range(effect.value.from, effect.value.to)]) : Decoration.none
    }
    return next
  },
  provide: (field) => EditorView.decorations.from(field),
})

const theme = EditorView.theme({
  '&': { fontSize: '0.8125rem', backgroundColor: 'var(--color-surface)', color: 'var(--color-text)', height: '100%' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.5' },
  '.cm-content': { padding: '8px 0' },
  '.cm-gutters': { backgroundColor: 'transparent', color: 'var(--color-muted)', border: 'none' },
  '.cm-cursor': { borderLeftColor: 'var(--color-text)' },
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground': { backgroundColor: 'var(--color-accent-soft)' },
  '.cm-tooltip': { backgroundColor: 'var(--color-raised)', border: '1px solid var(--color-line)', borderRadius: 'var(--radius-md)' },
  '.cm-tooltip-autocomplete > ul > li[aria-selected]': { backgroundColor: 'var(--color-accent-soft)', color: 'var(--color-text)' },
  '.cm-problem': { textDecoration: 'underline wavy var(--color-danger)', textUnderlineOffset: '3px' },
  '.cm-tip': { padding: '0.375rem 0.5rem', maxWidth: '24rem', maxHeight: '18rem', overflowY: 'auto', fontFamily: 'var(--font-sans)' },
  '.cm-tip strong': { fontFamily: 'var(--font-mono)' },
  '.cm-tip table': { marginTop: '0.25rem', fontSize: '0.75rem' },
  '.cm-tip td + td': { paddingLeft: '1rem', color: 'var(--color-muted)' },
  '.cm-completionDetail': { marginLeft: '0.75rem', fontStyle: 'normal', color: 'var(--color-muted)' },
  '.cm-placeholder': { color: 'var(--color-muted)' },
  '.cm-active-statement': { boxShadow: 'inset 2px 0 0 var(--color-accent)' },
  '.cm-flash': { backgroundColor: 'var(--color-warning-soft)' },
})

const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: 'var(--color-accent)', fontWeight: '500' },
  { tag: [tags.string, tags.special(tags.string)], color: 'var(--color-success)' },
  { tag: [tags.number, tags.bool, tags.null], color: 'var(--color-warning)' },
  { tag: tags.comment, color: 'var(--color-muted)', fontStyle: 'italic' },
])

/** Tab writes spaces, and moves marked lines. After Escape it leaves the editor, so that the keyboard is never caught. */
const tab: Command = (view) => {
  if (acceptCompletion(view)) return true
  if (view.state.selection.ranges.some(({ empty }) => !empty)) return indentMore(view)
  view.dispatch(view.state.update(view.state.replaceSelection('    '), { scrollIntoView: true, userEvent: 'input' }))
  return true
}

/** The word at the cursor, and then each time one more place that has the same text. */
const selectNext: Command = (view) => {
  const { state } = view
  const { main, ranges } = state.selection
  if (main.empty) {
    const word = state.wordAt(main.head)
    if (word) view.dispatch(state.update({ selection: { anchor: word.from, head: word.to } }))
    return true
  }
  const [text, wanted] = [state.doc.toString(), state.sliceDoc(main.from, main.to)]
  const isTaken = (from: number) => ranges.some((range) => range.from === from)
  let at = text.indexOf(wanted, main.to)
  if (at < 0) at = text.indexOf(wanted)
  while (at >= 0 && at < main.from && isTaken(at)) at = text.indexOf(wanted, at + wanted.length)
  if (at >= 0 && !isTaken(at)) view.dispatch(state.update({ selection: state.selection.addRange(EditorSelection.range(at, at + wanted.length)), scrollIntoView: true }))
  return true
}

function toDom({ title, about, rows, more }: Help): HTMLElement {
  const dom = document.createElement('div')
  dom.className = 'cm-tip'
  const name = document.createElement('strong')
  name.textContent = title
  const text = document.createElement('div')
  text.textContent = about
  dom.append(name, text)
  if (rows.length > 0) {
    const table = document.createElement('table')
    for (const { name: column, type } of rows) {
      const row = table.insertRow()
      row.insertCell().textContent = column
      row.insertCell().textContent = type
    }
    if (more > 0) table.insertRow().insertCell().textContent = `and ${more} more`
    dom.append(table)
  }
  return dom
}

export default function SqlEditorImpl(props: SqlEditorProps) {
  const { value, problem, ref } = props
  const parent = useRef<HTMLDivElement>(null)
  const view = useRef<EditorView>(null)
  const latest = useRef(props)
  useEffect(() => {
    latest.current = props
  })

  const run = (editor: EditorView, isInner: boolean) => {
    const text = editor.state.doc.toString()
    const { main } = editor.state.selection
    const hasSelection = !main.empty && editor.state.sliceDoc(main.from, main.to).trim() !== ''
    const range = isInner ? selectAt(text, main.head) : hasSelection ? { from: main.from, to: main.to } : statementAt(text, main.head)
    if (range) {
      if (isInner || hasSelection || statementsOf(text).length > 1) {
        editor.dispatch({ effects: setFlash.of(range) })
        setTimeout(() => {
          // It may be gone by now, with its tab.
          if (view.current === editor) editor.dispatch({ effects: setFlash.of(null) })
        }, 600)
      }
      latest.current.onRun(range)
    }
    return true
  }
  const format = (editor: EditorView) => {
    const text = editor.state.doc.toString()
    const formatted = formatSql(text)
    if (formatted === null) latest.current.onFormatFailed()
    else if (formatted !== text) {
      const head = Math.min(editor.state.selection.main.head, formatted.length)
      editor.dispatch({ changes: { from: 0, to: text.length, insert: formatted }, selection: { anchor: head }, userEvent: 'input.format' })
    }
    return true
  }
  const menuAtCursor = (editor: EditorView) => {
    const place = editor.coordsAtPos(editor.state.selection.main.head)
    if (place) latest.current.onMenu({ x: place.left, y: place.bottom })
    return true
  }
  const commands = useRef({ run, format, menuAtCursor })
  useEffect(() => {
    commands.current = { run, format, menuAtCursor }
  })

  useEffect(() => {
    if (!parent.current) return
    const { current } = latest
    const editor = new EditorView({
      parent: parent.current,
      state: EditorState.create({
        doc: current.value,
        // At the end, as if one had just written it.
        selection: { anchor: current.value.length },
        extensions: [
          lineNumbers(),
          history(),
          drawSelection(),
          EditorState.allowMultipleSelections.of(true),
          EditorView.clickAddsSelectionRange.of((event) => event.altKey),
          rectangularSelection({ eventFilter: (event) => event.altKey && event.shiftKey }),
          indentUnit.of('    '),
          bracketMatching(),
          closeBrackets(),
          autocompletion({ override: [(context) => latest.current.complete(context)] }),
          problemField,
          flashField,
          statementMarks,
          find,
          hoverTooltip((editor, position) => {
            const { marks, message } = editor.state.field(problemField)
            let found: { pos: number; end: number } | null = null
            marks.between(position, position, (pos, end) => {
              found = { pos, end }
            })
            if (found) return { ...(found as { pos: number; end: number }), create: () => ({ dom: toDom({ title: '', about: message, rows: [], more: 0 }) }) }
            const word = wordAt(editor.state.doc.toString(), position)
            const help = word && latest.current.help(word.text)
            return help ? { pos: word.from, end: word.to, create: () => ({ dom: toDom(help) }) } : null
          }),
          sql(),
          syntaxHighlighting(highlight),
          theme,
          EditorView.lineWrapping,
          keymap.of([
            // Shift comes first, or the entry without it would take both.
            { key: 'Mod-Shift-Enter', run: (editor) => commands.current.run(editor, true), preventDefault: true },
            { key: 'Mod-Enter', run: (editor) => commands.current.run(editor, false), preventDefault: true },
            { key: 'Shift-Alt-f', run: (editor) => commands.current.format(editor), preventDefault: true },
            { key: 'F1', run: (editor) => commands.current.menuAtCursor(editor), preventDefault: true },
            { key: 'Mod-d', run: selectNext, preventDefault: true },
            { key: 'Tab', run: tab, shift: indentLess },
            ...completionKeymap,
            ...findKeys,
            ...historyKeymap,
            ...defaultKeymap,
          ]),
          placeholder('Write a SQL query.'),
          EditorView.contentAttributes.of({ 'aria-label': 'SQL', spellcheck: 'false' }),
          EditorView.domEventHandlers({
            contextmenu: (event, editor) => {
              // With Shift there is the menu of the browser.
              if (event.shiftKey) return false
              const position = editor.posAtCoords({ x: event.clientX, y: event.clientY })
              const { main } = editor.state.selection
              if (position !== null && (position < main.from || position > main.to)) editor.dispatch({ selection: { anchor: position } })
              latest.current.onMenu({ x: event.clientX, y: event.clientY })
              return true
            },
          }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) latest.current.onChange(update.state.doc.toString())
            if (update.docChanged || update.selectionSet) latest.current.onCursor(update.state.selection.main.head)
          }),
        ],
      }),
    })
    view.current = editor
    latest.current.onCursor(editor.state.selection.main.head)
    // On a phone, the keyboard would cover half of the page.
    if (window.matchMedia('(pointer: fine)').matches) editor.focus()
    return () => {
      view.current = null
      editor.destroy()
    }
  }, [])

  useEffect(() => {
    const editor = view.current
    if (!editor || editor.state.doc.toString() === value) return
    editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: value } })
  }, [value])

  // By its content, so that an equal one does not come again and again.
  const problemKey = JSON.stringify(problem)
  useEffect(() => {
    view.current?.dispatch({ effects: setMarks.of({ problem: JSON.parse(problemKey) as Problem | null }) })
  }, [problemKey])

  useImperativeHandle(ref, () => {
    const act = (command: Command) => () => {
      const editor = view.current
      if (!editor) return
      editor.focus()
      command(editor)
    }
    return {
      insert: (text) => {
        const editor = view.current
        if (!editor) return
        editor.dispatch(editor.state.replaceSelection(text), { scrollIntoView: true })
        editor.focus()
      },
      select: (from, to = from) => {
        const editor = view.current
        if (!editor) return
        const { length } = editor.state.doc
        editor.dispatch({ selection: { anchor: Math.min(from, length), head: Math.min(to, length) }, scrollIntoView: true })
        editor.focus()
      },
      selection: () => {
        const { from, to, head } = view.current?.state.selection.main ?? { from: 0, to: 0, head: 0 }
        return { from, to, head }
      },
      run: act((editor) => commands.current.run(editor, false)),
      runInner: act((editor) => commands.current.run(editor, true)),
      format: act((editor) => commands.current.format(editor)),
      // These move the focus themselves.
      find: act(openFind),
      replace: act(openReplace),
      toggleComment: act(toggleComment),
      selectAll: act(selectAll),
      focus: act(() => true),
    }
  })

  return <div ref={parent} className="h-full min-h-0 overflow-hidden" />
}
