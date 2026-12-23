import { autocompletion, closeBrackets, type CompletionSource, completionKeymap } from '@codemirror/autocomplete'
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands'
import { sql, type SQLNamespace } from '@codemirror/lang-sql'
import { bracketMatching, HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { Compartment, EditorState, type Extension, StateEffect, StateField } from '@codemirror/state'
import { Decoration, type DecorationSet, drawSelection, EditorView, hoverTooltip, keymap, lineNumbers, placeholder as placeholderText } from '@codemirror/view'
import { tags } from '@lezer/highlight'
import { type Ref, useEffect, useImperativeHandle, useRef } from 'react'

export interface CodeEditorProps {
  value: string
  onChange: (value: string) => void
  /** Name for screen readers. */
  label: string
  language?: 'sql' | 'text'
  /** Tables and columns to complete, for example `{ events: ['event', 'timestamp'] }`. */
  schema?: SQLNamespace
  /** Runs on Ctrl+Enter or Cmd+Enter. */
  onSubmit?: () => void
  placeholder?: string
  readOnly?: boolean
  /** CSS height. Grows with the text without it. */
  height?: string
  /** Suggests instead of `schema`, for example what the server knows. */
  complete?: CompletionSource
  /** Underlines a part of the text and says why. */
  problem?: EditorProblem | null
  ref?: Ref<EditorHandle>
}

export interface EditorProblem {
  /** Positions in the text. When both are 0, nothing is underlined. */
  start: number
  end: number
  message: string
}

export interface EditorHandle {
  /** Writes at the cursor, over what is selected, and goes on typing there. */
  insert: (text: string) => void
  /** Goes to a place in the text. */
  select: (start: number, end?: number) => void
}

const setProblem = StateEffect.define<EditorProblem | null>()

/** The underlined part, which moves with the text around it. */
const problemField = StateField.define<{ marks: DecorationSet; message: string }>({
  create: () => ({ marks: Decoration.none, message: '' }),
  update(value, transaction) {
    let next = transaction.docChanged ? { ...value, marks: value.marks.map(transaction.changes) } : value
    for (const effect of transaction.effects) {
      if (!effect.is(setProblem)) continue
      const { length } = transaction.state.doc
      const { start = 0, end = 0, message = '' } = effect.value ?? {}
      // A mistake at the end of the text has no letters to underline: take the last one.
      const to = Math.min(Math.max(end, start + 1), length)
      const from = Math.min(start, to - 1)
      const isVisible = end > 0 && length > 0
      const mark = Decoration.mark({ class: 'cm-problem', attributes: { 'aria-invalid': 'true' } })
      next = { marks: isVisible ? Decoration.set([mark.range(from, to)]) : Decoration.none, message }
    }
    return next
  },
  provide: (field) => EditorView.decorations.from(field, ({ marks }) => marks),
})

const problemTooltip = hoverTooltip((view, position) => {
  const { marks, message } = view.state.field(problemField)
  let found: { pos: number; end: number } | null = null
  marks.between(position, position, (pos, end) => {
    found = { pos, end }
  })
  if (!found) return null
  const { pos, end } = found as { pos: number; end: number }
  return {
    pos,
    end,
    create: () => {
      const dom = document.createElement('div')
      dom.className = 'cm-problem-text'
      dom.textContent = message
      return { dom }
    },
  }
})

const theme = EditorView.theme({
  '&': { fontSize: '0.8125rem', backgroundColor: 'var(--color-surface)', color: 'var(--color-text)', height: '100%' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.5' },
  '.cm-gutters': { backgroundColor: 'transparent', color: 'var(--color-muted)', border: 'none' },
  '.cm-cursor': { borderLeftColor: 'var(--color-text)' },
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground': {
    backgroundColor: 'var(--color-accent-soft)',
  },
  '.cm-tooltip': {
    backgroundColor: 'var(--color-raised)',
    border: '1px solid var(--color-line)',
    borderRadius: 'var(--radius-md)',
  },
  '.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'var(--color-accent-soft)',
    color: 'var(--color-text)',
  },
  '.cm-problem': { textDecoration: 'underline wavy var(--color-danger)', textUnderlineOffset: '3px' },
  '.cm-problem-text': { padding: '0.25rem 0.5rem', maxWidth: '24rem' },
  '.cm-completionDetail': { marginLeft: '0.75rem', fontStyle: 'normal', color: 'var(--color-muted)' },
  '.cm-placeholder': { color: 'var(--color-muted)' },
})

const highlight = HighlightStyle.define([
  { tag: tags.keyword, color: 'var(--color-accent)', fontWeight: '500' },
  { tag: [tags.string, tags.special(tags.string)], color: 'var(--color-success)' },
  { tag: [tags.number, tags.bool, tags.null], color: 'var(--color-warning)' },
  { tag: tags.comment, color: 'var(--color-muted)', fontStyle: 'italic' },
])

function languageOf({ language = 'sql', schema }: CodeEditorProps): Extension {
  return language === 'sql' ? sql(schema ? { schema } : {}) : []
}

const accessOf = ({ readOnly = false }: CodeEditorProps): Extension => [
  EditorState.readOnly.of(readOnly),
  EditorView.editable.of(!readOnly),
]

export default function CodeEditorImpl(props: CodeEditorProps) {
  const { value, label, language, schema, readOnly, height, problem = null, ref } = props
  const parent = useRef<HTMLDivElement>(null)
  const view = useRef<EditorView>(null)
  const parts = useRef({ language: new Compartment(), access: new Compartment(), label: new Compartment() })
  const latest = useRef(props)
  useEffect(() => {
    latest.current = props
  })

  useEffect(() => {
    if (!parent.current) return
    const { current } = latest
    const editor = new EditorView({
      parent: parent.current,
      state: EditorState.create({
        doc: current.value,
        extensions: [
          lineNumbers(),
          history(),
          drawSelection(),
          bracketMatching(),
          closeBrackets(),
          current.complete
            ? autocompletion({ override: [(context) => latest.current.complete?.(context) ?? null] })
            : autocompletion(),
          problemField,
          problemTooltip,
          syntaxHighlighting(highlight),
          theme,
          EditorView.lineWrapping,
          keymap.of([
            {
              key: 'Mod-Enter',
              run: () => {
                latest.current.onSubmit?.()
                return true
              },
            },
            // Tab moves focus on, so the keyboard is never caught in the editor.
            ...completionKeymap,
            ...historyKeymap,
            ...defaultKeymap,
          ]),
          placeholderText(current.placeholder ?? ''),
          parts.current.language.of(languageOf(current)),
          parts.current.access.of(accessOf(current)),
          parts.current.label.of(EditorView.contentAttributes.of({ 'aria-label': current.label })),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) latest.current.onChange(update.state.doc.toString())
          }),
        ],
      }),
    })
    view.current = editor
    return () => editor.destroy()
  }, [])

  useEffect(() => {
    const editor = view.current
    if (!editor || editor.state.doc.toString() === value) return
    editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: value } })
  }, [value])

  useEffect(() => {
    view.current?.dispatch({
      effects: [
        parts.current.language.reconfigure(languageOf(latest.current)),
        parts.current.access.reconfigure(accessOf(latest.current)),
        parts.current.label.reconfigure(EditorView.contentAttributes.of({ 'aria-label': label })),
      ],
    })
  }, [language, schema, readOnly, label])

  // By its content, so that an equal one does not come again and again.
  const problemKey = JSON.stringify(problem)
  useEffect(() => {
    view.current?.dispatch({ effects: setProblem.of(JSON.parse(problemKey) as EditorProblem | null) })
  }, [problemKey])

  useImperativeHandle(ref, () => ({
    insert: (text) => {
      const editor = view.current
      if (!editor) return
      editor.dispatch(editor.state.replaceSelection(text), { scrollIntoView: true })
      editor.focus()
    },
    select: (start, end = start) => {
      const editor = view.current
      if (!editor) return
      const { length } = editor.state.doc
      editor.dispatch({
        selection: { anchor: Math.min(start, length), head: Math.min(end, length) },
        scrollIntoView: true,
      })
      editor.focus()
    },
  }))

  return (
    <div
      ref={parent}
      style={{ height }}
      className="overflow-auto rounded-md border border-control focus-within:border-accent focus-within:outline-1 focus-within:outline-accent"
    />
  )
}
