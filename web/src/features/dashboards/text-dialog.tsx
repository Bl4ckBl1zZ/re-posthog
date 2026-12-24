import { Bold, Code, Heading1, Heading2, Heading3, Italic, Link as LinkIcon, List, ListOrdered, type LucideIcon, Minus } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TYPING } from '@/components/field'
import { Switch } from '@/components/switch'
import { cx } from '@/lib/cx'

import { Markdown } from './markdown'

const MOST = 4000

export interface Selected {
  text: string
  from: number
  to: number
}

/** Puts signs around what is selected, or takes them away if they are there. */
export function around({ text, from, to }: Selected, sign: string, usual: string): Selected {
  const chosen = text.slice(from, to)
  if (text.slice(from - sign.length, from) === sign && text.slice(to, to + sign.length) === sign && chosen !== '') {
    return { text: text.slice(0, from - sign.length) + chosen + text.slice(to + sign.length), from: from - sign.length, to: to - sign.length }
  }
  const inside = chosen === '' ? usual : chosen
  return { text: text.slice(0, from) + sign + inside + sign + text.slice(to), from: from + sign.length, to: from + sign.length + inside.length }
}

const MARK = /^(#{1,6}\s+|[-*+]\s+|\d+[.)]\s+)/

/** Starts each selected line with a mark in place of the one it has, or takes it away if all have it already. */
export function atStart({ text, from, to }: Selected, markOf: (index: number) => string): Selected {
  const start = text.lastIndexOf('\n', from - 1) + 1
  const next = text.indexOf('\n', to)
  const end = next === -1 ? text.length : next
  const lines = text.slice(start, end).split('\n')
  const have = lines.every((line, index) => line.startsWith(markOf(index)))
  const changed = lines.map((line, index) => (have ? '' : markOf(index)) + line.replace(MARK, '')).join('\n')
  return { text: text.slice(0, start) + changed + text.slice(end), from: start, to: start + changed.length }
}

type Change = (now: Selected) => Selected
const TOOLS: { label: string; icon: LucideIcon; keys?: string; change: Change }[] = [
  { label: 'Heading 1', icon: Heading1, change: (now) => atStart(now, () => '# ') },
  { label: 'Heading 2', icon: Heading2, change: (now) => atStart(now, () => '## ') },
  { label: 'Heading 3', icon: Heading3, change: (now) => atStart(now, () => '### ') },
  { label: 'Bold', icon: Bold, keys: 'b', change: (now) => around(now, '**', 'bold') },
  { label: 'Italic', icon: Italic, keys: 'i', change: (now) => around(now, '*', 'italic') },
  { label: 'Code', icon: Code, change: (now) => around(now, '`', 'code') },
  { label: 'List', icon: List, change: (now) => atStart(now, () => '- ') },
  { label: 'Numbered list', icon: ListOrdered, change: (now) => atStart(now, (index) => `${index + 1}. `) },
  {
    label: 'Link',
    icon: LinkIcon,
    keys: 'k',
    change: ({ text, from, to }) => {
      const label = text.slice(from, to) || 'text'
      const start = from + label.length + 3
      return { text: `${text.slice(0, from)}[${label}](https://)${text.slice(to)}`, from: start, to: start + 'https://'.length }
    },
  },
  { label: 'Line', icon: Minus, change: ({ text, to }) => ({ text: `${text.slice(0, to)}\n\n---\n\n${text.slice(to)}`, from: to + 7, to: to + 7 }) },
]

interface TextDialogProps {
  body: string
  transparent: boolean
  isNew: boolean
  pending: boolean
  error: Error | null
  onSave: (body: string, transparent: boolean) => void
  onClose: () => void
}

/** Writes a text tile. What it looks like is beside it while somebody types. */
export function TextDialog({ body, transparent, isNew, pending, error, onSave, onClose }: TextDialogProps) {
  const [text, setText] = useState(body)
  const [isTransparent, setTransparent] = useState(transparent)
  const box = useRef<HTMLTextAreaElement>(null)
  /** Where the cursor goes after a button has changed the text. */
  const select = useRef<{ from: number; to: number } | null>(null)
  useEffect(() => {
    if (!select.current || !box.current) return
    box.current.focus()
    box.current.setSelectionRange(select.current.from, select.current.to)
    select.current = null
  }, [text])
  const apply = (change: Change) => {
    const element = box.current
    if (!element) return
    const next = change({ text, from: element.selectionStart, to: element.selectionEnd })
    select.current = next
    setText(next.text)
  }
  const canSave = text.trim() !== '' && text.length <= MOST
  const save = () => canSave && !pending && onSave(text, isTransparent)
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title={isNew ? 'Add text' : 'Edit text'}>
      <div className="flex flex-col gap-3">
        {error && <Banner tone="danger">{error.message}</Banner>}
        <div className="grid gap-3 md:grid-cols-2">
          <div className="flex min-w-0 flex-col rounded-md border border-control focus-within:border-accent">
            <div role="toolbar" aria-label="Formatting" className="flex flex-wrap gap-0.5 border-b border-line p-1">
              {TOOLS.map(({ label, icon: Icon, change }) => (
                <IconButton key={label} size="sm" label={label} icon={<Icon size={14} aria-hidden />} onClick={() => apply(change)} />
              ))}
            </div>
            <textarea
              ref={box}
              autoFocus
              aria-label="Text"
              value={text}
              rows={12}
              placeholder="Write something. The signs of Markdown work too."
              onChange={(event) => setText(event.target.value)}
              onKeyDown={(event) => {
                if (!(event.ctrlKey || event.metaKey)) return
                const tool = TOOLS.find(({ keys }) => keys === event.key.toLowerCase())
                if (!tool && event.key !== 'Enter') return
                event.preventDefault()
                if (tool) apply(tool.change)
                else save()
              }}
              className={cx('min-h-60 flex-1 resize-y rounded-b-md bg-surface p-2.5 text-sm outline-none', TYPING)}
            />
          </div>
          <section aria-label="Preview" className="flex min-w-0 flex-col rounded-md border border-line">
            <p className="border-b border-line px-3 py-1.5 text-xs text-muted">Preview</p>
            <div className="max-h-96 overflow-y-auto p-3">{text.trim() === '' ? <p className="text-muted">Nothing yet.</p> : <Markdown text={text} />}</div>
          </section>
        </div>
        {text.length > MOST - 500 && (
          <p className={text.length > MOST ? 'text-danger' : 'text-muted'}>
            {text.length} of {MOST} letters
          </p>
        )}
        <Switch label="Transparent background" hint="Without the box around the text." checked={isTransparent} onChange={setTransparent} />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={pending} disabled={!canSave} onClick={save}>
            {isNew ? 'Add text' : 'Save'}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
