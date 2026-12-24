import type { ReactNode } from 'react'

import { Banner } from '@/components/banner'
import { Dialog, DialogActions } from '@/components/dialog'

interface AskDialogProps {
  open: boolean
  onClose: () => void
  title: string
  children?: ReactNode
  error?: Error | null
  /** Buttons, the main one last. */
  actions: ReactNode
  size?: 'sm' | 'md' | 'lg'
}

/** A question with more than one answer, or one whose answer destroys nothing. For the others there is `ConfirmDialog`. */
export function AskDialog({ open, onClose, title, children, error = null, actions, size = 'md' }: AskDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={title} size={size}>
      <div className="flex flex-col gap-3">
        {children}
        {error && <Banner tone="danger">{error.message}</Banner>}
        <DialogActions>{actions}</DialogActions>
      </div>
    </Dialog>
  )
}
