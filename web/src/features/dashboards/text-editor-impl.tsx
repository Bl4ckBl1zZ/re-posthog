import { defaultKeymap, history, historyKeymap } from '@codemirror/commands'
import { EditorState, type Range } from '@codemirror/state'
import { type Command, Decoration, drawSelection, EditorView, keymap, placeholder, WidgetType } from '@codemirror/view'
import { type Ref, useEffect, useImperativeHandle, useRef } from 'react'

import { formOf, type InlineStyle, nextItem, type Selected } from './text-format'

export interface TextEditorHandle {
  /** Changes the text at the cursor, and goes on typing there. */
  apply: (change: (now: Selected) => Selected) => void
}

export interface TextEditorProps {
  /** What it starts with. Later it only says what was typed. */
  value: string
  onChange: (value: string) => void
  /** Name for screen readers. */
  label: string
  placeholder: string
  /** What a letter does together with Ctrl or Cmd. */
  keys: Readonly<Record<string, (now: Selected) => Selected>>
  /** Ctrl+Enter or Cmd+Enter. */
  onSubmit: () => void
  ref?: Ref<TextEditorHandle>
}

class Dot extends WidgetType {
  override eq() {
    return true
  }
  override toDOM() {
    const dot = document.createElement('span')
    dot.textContent = '•'
    dot.className = 'cm-dot'
    return dot
  }
}

const hidden = Decoration.replace({})
const dot = Decoration.replace({ widget: new Dot() })
const faint = Decoration.mark({ class: 'cm-sign' })
const STYLES: Record<InlineStyle, Decoration> = {
  bold: Decoration.mark({ class: 'cm-bold' }),
  italic: Decoration.mark({ class: 'cm-italic' }),
  code: Decoration.mark({ class: 'cm-inline-code' }),
  link: Decoration.mark({ class: 'cm-a' }),
  image: Decoration.mark({ class: 'cm-sign' }),
}

/** The text looks as in the tile. Signs are only there, and faint, where the cursor is. */
const form = EditorView.decorations.compute(['doc', 'selection'], (state) => {
  const { lines, parts } = formOf(state.doc.toString())
  const isTouched = (from: number, to: number) => state.selection.ranges.some((range) => range.from <= to && range.to >= from)
  const marks: Range<Decoration>[] = []
  for (const { from, to, style, level, sign } of lines) {
    const isHere = isTouched(from, to)
    if (style === 'heading') marks.push(Decoration.line({ class: `cm-heading cm-heading-${Math.min(level, 4)}` }).range(from))
    if (style === 'rule' && !isHere) marks.push(Decoration.line({ class: 'cm-rule' }).range(from))
    const [start, end] = sign
    if (isHere || style === 'number') marks.push(faint.range(start, end))
    else marks.push((style === 'bullet' ? dot : hidden).range(start, end))
  }
  for (const { from, to, style, signs } of parts) {
    marks.push(STYLES[style].range(from, to))
    const isHere = isTouched(from, to)
    for (const [start, end] of signs) marks.push((isHere ? faint : hidden).range(start, end))
  }
  return Decoration.set(marks, true)
})

const theme = EditorView.theme({
  '&': { fontSize: '0.875rem', backgroundColor: 'var(--color-surface)', color: 'var(--color-text)' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'inherit', lineHeight: '1.5', minHeight: '15rem', maxHeight: '26rem', overflowY: 'auto' },
  '.cm-content': { padding: '10px 0' },
  '.cm-line': { padding: '0 10px' },
  '.cm-cursor': { borderLeftColor: 'var(--color-text)' },
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground': { backgroundColor: 'var(--color-accent-soft)' },
  '.cm-placeholder, .cm-sign': { color: 'var(--color-muted)' },
  '.cm-heading': { fontWeight: '600' },
  '.cm-heading-1': { fontSize: '1.25rem' },
  '.cm-heading-2': { fontSize: '1.125rem' },
  '.cm-heading-3': { fontSize: '1rem' },
  '.cm-rule': { backgroundImage: 'linear-gradient(var(--color-line), var(--color-line))', backgroundSize: 'calc(100% - 20px) 1px', backgroundPosition: 'center', backgroundRepeat: 'no-repeat' },
  '.cm-dot': { display: 'inline-block', width: '0.75em' },
  '.cm-bold': { fontWeight: '600' },
  '.cm-italic': { fontStyle: 'italic' },
  '.cm-inline-code': { fontFamily: 'var(--font-mono)', fontSize: '0.75rem', backgroundColor: 'var(--color-sunken)', borderRadius: 'var(--radius-sm)', padding: '0 4px' },
  '.cm-a': { color: 'var(--color-accent)', textDecoration: 'underline' },
})

/** Replaces only what is different, so that undoing goes back to the right place. */
function applyTo(view: EditorView, change: (now: Selected) => Selected) {
  const before = view.state.doc.toString()
  const { from, to } = view.state.selection.main
  const next = change({ text: before, from, to })
  let start = 0
  while (start < before.length && start < next.text.length && before[start] === next.text[start]) start++
  let same = 0
  while (same < before.length - start && same < next.text.length - start && before.at(-1 - same) === next.text.at(-1 - same)) same++
  view.dispatch({
    changes: { from: start, to: before.length - same, insert: next.text.slice(start, next.text.length - same) },
    selection: { anchor: next.from, head: next.to },
    scrollIntoView: true,
    userEvent: 'input',
  })
  view.focus()
}

const goOn: Command = (view) => {
  const { state } = view
  const { head, empty } = state.selection.main
  const line = state.doc.lineAt(head)
  const next = empty && head === line.to ? nextItem(line.text) : null
  if (next === null) return false
  if (next === 'end') view.dispatch(state.update({ changes: { from: line.from, to: line.to }, userEvent: 'delete' }))
  else view.dispatch(state.update(state.replaceSelection(next.insert), { scrollIntoView: true, userEvent: 'input' }))
  return true
}

export default function TextEditorImpl(props: TextEditorProps) {
  const parent = useRef<HTMLDivElement>(null)
  const view = useRef<EditorView>(null)
  const latest = useRef(props)
  useEffect(() => {
    latest.current = props
  })
  useEffect(() => {
    if (!parent.current) return
    const { current } = latest
    // The editor counts every line break as one sign, and old texts can have two.
    const doc = current.value.replace(/\r\n?/g, '\n')
    const editor = new EditorView({
      parent: parent.current,
      state: EditorState.create({
        doc,
        selection: { anchor: doc.length },
        extensions: [
          history(),
          drawSelection(),
          EditorView.lineWrapping,
          form,
          theme,
          keymap.of([
            {
              key: 'Mod-Enter',
              run: () => {
                latest.current.onSubmit()
                return true
              },
            },
            ...Object.keys(current.keys).map((key) => ({
              key: `Mod-${key}`,
              run: (editor: EditorView) => {
                const change = latest.current.keys[key]
                if (change) applyTo(editor, change)
                return true
              },
            })),
            { key: 'Enter', run: goOn },
            // Tab moves focus on, so the keyboard is never caught here.
            ...historyKeymap,
            ...defaultKeymap,
          ]),
          placeholder(current.placeholder),
          EditorView.contentAttributes.of({ 'aria-label': current.label, spellcheck: 'true' }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) latest.current.onChange(update.state.doc.toString())
          }),
        ],
      }),
    })
    view.current = editor
    editor.focus()
    return () => editor.destroy()
  }, [])
  useImperativeHandle(props.ref, () => ({ apply: (change) => view.current && applyTo(view.current, change) }))
  return <div ref={parent} className="min-w-0" />
}
