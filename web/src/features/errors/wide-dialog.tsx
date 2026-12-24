import { Dialog as Base } from '@base-ui/react/dialog'
import { X } from 'lucide-react'
import type { ReactNode } from 'react'

import { IconButton } from '@/components/button'

interface WideDialogProps {
  title: string
  open: boolean
  onClose: () => void
  children: ReactNode
}

/** Takes most of the window, for a list with a player beside it. */
export function WideDialog({ title, open, onClose, children }: WideDialogProps) {
  return (
    <Base.Root open={open} onOpenChange={(next) => !next && onClose()}>
      <Base.Portal>
        <Base.Backdrop className="fixed inset-0 z-40 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <Base.Popup
          data-dialog
          className="fixed top-1/2 left-1/2 z-40 flex h-[calc(100dvh-2rem)] w-[min(100rem,calc(100vw-2rem))] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-line bg-raised shadow-popup outline-none"
        >
          <div className="flex items-center gap-2 border-b border-line py-1 pr-1 pl-4">
            <Base.Title className="min-w-0 flex-1 truncate font-semibold">{title}</Base.Title>
            <Base.Close render={<IconButton label="Close" icon={<X size={16} aria-hidden />} />} />
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto p-4">{children}</div>
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}
