import { autocompletion, closeBrackets, completionKeymap } from '@codemirror/autocomplete'
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands'
import { sql, type SQLNamespace } from '@codemirror/lang-sql'
import { bracketMatching, HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { Compartment, EditorState, type Extension } from '@codemirror/state'
import { drawSelection, EditorView, keymap, lineNumbers, placeholder as placeholderText } from '@codemirror/view'
import { tags } from '@lezer/highlight'
import { useEffect, useRef } from 'react'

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
}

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
  const { value, label, language, schema, readOnly, height } = props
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
          autocompletion(),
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

  return (
    <div
      ref={parent}
      style={{ height }}
      className="overflow-auto rounded-md border border-control focus-within:border-accent focus-within:outline-1 focus-within:outline-accent"
    />
  )
}
