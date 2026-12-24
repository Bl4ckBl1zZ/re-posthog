import { ArrowDown, ArrowRight, ArrowUp, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input, TextField } from '@/components/field'
import { Form } from '@/components/form'

import type { PathCleaning } from './api'
import { useEnvironmentSave } from './save'

/** The path as charts will show it. Null for a pattern that only the server understands. */
export function cleanPath(path: string, rules: readonly PathCleaning[]): string | null {
  try {
    return rules.reduce((text, { regex, alias = '' }) => text.replace(new RegExp(regex, 'g'), () => alias), path)
  } catch {
    return null
  }
}

/** `null` is a new rule, a number the place of one that is there. */
type Editing = { at: number | null } | null

export function PathRules({ rules, disabled }: { rules: readonly PathCleaning[]; disabled: boolean }) {
  const { save } = useEnvironmentSave()
  const [editing, setEditing] = useState<Editing>(null)
  const [example, setExample] = useState('')
  const send = (next: readonly PathCleaning[]) =>
    save.mutate({ path_cleaning_filters: next.map((rule, order) => ({ ...rule, order })) })
  const move = (index: number, by: 1 | -1) => {
    const rule = rules[index]
    if (rule) send(rules.toSpliced(index, 1).toSpliced(index + by, 0, rule))
  }
  const open = editing?.at === null || editing === null ? undefined : rules[editing.at]
  return (
    <div className="flex max-w-3xl flex-col gap-4">
      {rules.length > 0 && (
        <ol aria-label="Path cleaning rules" className="flex flex-col divide-y divide-line rounded-md border border-line bg-surface">
          {rules.map((rule, index) => (
            <li key={index} className="flex min-h-11 items-center gap-2 px-3 py-1.5">
              <span className="w-5 shrink-0 text-muted">{index + 1}</span>
              <span className="flex min-w-0 flex-1 flex-wrap items-center gap-2 font-mono text-xs">
                <code className="rounded-sm bg-sunken px-1.5 py-0.5 wrap-anywhere">{rule.regex}</code>
                <ArrowRight size={14} className="shrink-0 text-muted" aria-label="becomes" />
                <code className="rounded-sm bg-sunken px-1.5 py-0.5 wrap-anywhere">{rule.alias || '(nothing)'}</code>
              </span>
              {!disabled && (
                <span className="flex shrink-0">
                  <IconButton size="sm" label={`Move rule ${index + 1} up`} icon={<ArrowUp size={14} aria-hidden />} disabled={index === 0} onClick={() => move(index, -1)} />
                  <IconButton
                    size="sm"
                    label={`Move rule ${index + 1} down`}
                    icon={<ArrowDown size={14} aria-hidden />}
                    disabled={index === rules.length - 1}
                    onClick={() => move(index, 1)}
                  />
                  <IconButton size="sm" label={`Edit rule ${index + 1}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing({ at: index })} />
                  <IconButton size="sm" label={`Remove rule ${index + 1}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => send(rules.toSpliced(index, 1))} />
                </span>
              )}
            </li>
          ))}
        </ol>
      )}
      {!disabled && (
        <div>
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => setEditing({ at: null })}>
            Add rule
          </Button>
        </div>
      )}
      <div>
        <p className="mb-2">Do you want to see what a path becomes? Try it here.</p>
        <div className="flex flex-col items-center gap-2 sm:flex-row">
          <Input mono aria-label="Try a path" placeholder="Enter a path to test" value={example} onValueChange={setExample} />
          <ArrowRight size={16} className="shrink-0 rotate-90 text-muted sm:rotate-0" aria-hidden />
          <output aria-label="Cleaned path" className="flex min-h-8 w-full items-center rounded-md border border-line px-2.5 font-mono text-xs wrap-anywhere">
            {example !== '' && (cleanPath(example, rules) ?? 'Only the server understands one of the patterns.')}
          </output>
        </div>
      </div>
      {editing !== null && (
        <RuleDialog
          rule={open}
          onClose={() => setEditing(null)}
          onSave={(rule) => {
            send(editing.at === null ? [...rules, rule] : rules.with(editing.at, { ...open, ...rule }))
            setEditing(null)
          }}
        />
      )}
    </div>
  )
}

function RuleDialog({ rule, onClose, onSave }: { rule: PathCleaning | undefined; onClose: () => void; onSave: (rule: PathCleaning) => void }) {
  return (
    <Dialog
      open
      onOpenChange={(next) => !next && onClose()}
      title={rule ? 'Edit path cleaning rule' : 'Add path cleaning rule'}
      description="Rules run from top to bottom, each on what the one before has left."
    >
      <Form<{ regex: string; alias: string }> onSubmit={({ regex, alias }) => onSave({ regex, alias })}>
        <TextField
          mono
          autoFocus
          required
          label="Regex"
          name="regex"
          placeholder="/merchant/\d+/dashboard$"
          defaultValue={rule?.regex ?? ''}
          autoComplete="off"
        />
        <TextField
          mono
          label="Alias"
          name="alias"
          placeholder="/merchant/<id>/dashboard"
          hint="What stands there in place of the text that fits. Use <id> for a part that changes."
          defaultValue={rule?.alias ?? ''}
          autoComplete="off"
        />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary">
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
