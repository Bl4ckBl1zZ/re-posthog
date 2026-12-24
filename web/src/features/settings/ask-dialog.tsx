import type { ReactNode } from 'react'

import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'

interface AskDialogProps {
  open: boolean
  onClose: () => void
  title: string
  children: ReactNode
  confirmLabel: string
  onConfirm: () => void
  pending?: boolean
  /** Something that has to be known first is still loading. */
  waiting?: boolean
  error?: Error | null
}

/** Asks before something that changes a lot, but destroys nothing. For the rest there is `ConfirmDialog`. */
export function AskDialog({ open, onClose, title, children, confirmLabel, onConfirm, pending = false, waiting = false, error = null }: AskDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={title} size="sm" closable={!pending}>
      <div className="flex flex-col gap-4">
        <div>{children}</div>
        {error && <Banner tone="danger">{error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose} disabled={pending}>
            Cancel
          </Button>
          <Button variant="primary" onClick={onConfirm} loading={pending || waiting}>
            {confirmLabel}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
