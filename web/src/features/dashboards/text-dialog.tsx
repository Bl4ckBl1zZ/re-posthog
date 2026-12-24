import { Bold, Code, Heading1, Heading2, Heading3, Italic, Link as LinkIcon, List, ListOrdered, type LucideIcon, Minus } from 'lucide-react'
import { useRef, useState } from 'react'

import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Switch } from '@/components/switch'

import { TextEditor, type TextEditorHandle } from './text-editor'
import { around, atStart, type Selected } from './text-format'

const MOST = 4000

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
/** What a letter does together with Ctrl or Cmd. */
const KEYS = Object.fromEntries(TOOLS.flatMap(({ keys, change }) => (keys === undefined ? [] : [[keys, change]])))

interface TextDialogProps {
  body: string
  transparent: boolean
  isNew: boolean
  pending: boolean
  error: Error | null
  onSave: (body: string, transparent: boolean) => void
  onClose: () => void
}

/** Writes a text tile, in one box that shows the text as it will look. What is stored is Markdown. */
export function TextDialog({ body, transparent, isNew, pending, error, onSave, onClose }: TextDialogProps) {
  const [text, setText] = useState(body)
  const [isTransparent, setTransparent] = useState(transparent)
  const box = useRef<TextEditorHandle>(null)
  const canSave = text.trim() !== '' && text.length <= MOST
  const save = () => canSave && !pending && onSave(text, isTransparent)
  return (
    <Dialog open size="md" onOpenChange={(open) => !open && onClose()} title={isNew ? 'Add text' : 'Edit text'}>
      <div className="flex flex-col gap-3">
        {error && <Banner tone="danger">{error.message}</Banner>}
        <div className="flex min-w-0 flex-col overflow-hidden rounded-md border border-control focus-within:border-accent">
          <div role="toolbar" aria-label="Formatting" className="flex flex-wrap gap-0.5 border-b border-line p-1">
            {TOOLS.map(({ label, icon: Icon, change }) => (
              <IconButton key={label} size="sm" label={label} icon={<Icon size={14} aria-hidden />} onClick={() => box.current?.apply(change)} />
            ))}
          </div>
          <TextEditor ref={box} label="Text" value={body} placeholder="Write something. The signs of Markdown work too." keys={KEYS} onChange={setText} onSubmit={save} />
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
