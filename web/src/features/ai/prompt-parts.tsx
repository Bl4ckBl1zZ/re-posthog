import { useNavigate } from '@tanstack/react-router'
import { useQueryClient } from '@tanstack/react-query'
import { useMemo } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'

import { duplicatePrompt, type PromptAuthor } from './api'
import { diffLines } from './diff'

export const asText = (prompt: unknown) => (typeof prompt === 'string' ? prompt : JSON.stringify(prompt, null, 2))
export const authorName = (author: PromptAuthor | null) => author?.first_name || author?.email || 'Unknown'
export const NAME_HINT = 'Letters, digits, - and _. Your app asks for it, and it cannot be changed later.'

const LOOKS = { same: '', added: 'bg-success-soft', removed: 'bg-danger-soft' }
const SIGNS = { same: ' ', added: '+', removed: '−' }

/** Two texts as one, with what was taken out and put in. */
export function Diff({ before, after, label }: { before: string; after: string; label: string }) {
  const lines = useMemo(() => diffLines(before, after), [before, after])
  if (before === after) return <p className="text-muted">Both are the same.</p>
  return (
    <div tabIndex={0} role="region" aria-label={label} className="max-h-[60vh] overflow-auto rounded-md border border-line bg-page font-mono text-xs leading-5">
      {lines.map(({ kind, text }, index) => (
        <div key={index} className={cx('flex', LOOKS[kind])}>
          <span aria-hidden className="w-6 shrink-0 text-center text-muted select-none">
            {SIGNS[kind]}
          </span>
          {kind !== 'same' && <span className="sr-only">{kind === 'added' ? 'Added: ' : 'Removed: '}</span>}
          <span className="min-w-0 flex-1 pr-3 whitespace-pre-wrap wrap-anywhere">{text || ' '}</span>
        </div>
      ))}
    </div>
  )
}

/** A copy of the newest version under another name. Labels stay with the first one. */
export function DuplicatePrompt({ teamId, name, onClose }: { teamId: number; name: string | null; onClose: () => void }) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const duplicate = useMutation({
    mutationFn: (newName: string) => duplicatePrompt(teamId, name ?? '', newName),
    onSuccess: async (made) => {
      onClose()
      toast.success(`Duplicated as ${made.name}`)
      await client.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
      await navigate({ to: '/project/$teamId/ai/prompts/$name', params: { teamId, name: made.name } })
    },
  })
  return (
    <Dialog open={name !== null} onOpenChange={(open) => !open && onClose()} title="Duplicate prompt" description="The copy starts with the newest version, and has a history of its own.">
      <Form<{ name: string }> onSubmit={(values) => duplicate.mutate(values.name.trim())} error={duplicate.error}>
        <TextField label="Name of the copy" name="name" required defaultValue={`${name ?? ''}-copy`} hint={NAME_HINT} autoComplete="off" />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={duplicate.isPending}>
            Duplicate
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
