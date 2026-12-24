import { useState } from 'react'

import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'

interface NameDialogProps {
  title: string
  submit: string
  /** What is in the box at the start. */
  name: string
  isSaving: boolean
  error: Error | null
  onSave: (name: string) => void
  onClose: () => void
}

/** Asks for the name of an insight. Show it only while it is open, so that it starts anew. */
export function NameDialog({ title, submit, name: first, isSaving, error, onSave, onClose }: NameDialogProps) {
  const [name, setName] = useState(first)
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={title} size="sm">
      <Form error={error} onSubmit={() => name.trim() !== '' && onSave(name.trim())}>
        <TextField label="Name" name="name" required maxLength={400} placeholder="Please enter the new name" value={name} onValueChange={setName} />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={isSaving} disabled={name.trim() === ''}>
            {submit}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
