import { AlertDialog } from '@base-ui/react/alert-dialog'
import { Dialog as Base } from '@base-ui/react/dialog'
import { useBlocker } from '@tanstack/react-router'
import { X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { cx } from '@/lib/cx'

import { Banner } from './banner'
import { Button, IconButton } from './button'
import { TextField } from './field'

const BACKDROP =
  'fixed inset-0 z-40 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0'
const PANEL =
  'fixed top-1/2 left-1/2 z-40 flex max-h-[calc(100dvh-2rem)] w-[calc(100vw-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-line bg-raised shadow-popup outline-none transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0'

interface DialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  description?: ReactNode
  children: ReactNode
  size?: 'sm' | 'md' | 'lg'
  /** Escape, clicks outside and the Back button do nothing, for content that is shown once. */
  sticky?: boolean
  /** False while it must not be closed at all, for example until a new key has arrived. */
  closable?: boolean
}

const SIZES = { sm: 'max-w-sm', md: 'max-w-lg', lg: 'max-w-3xl' }

/** Is a dialog open that asks for an answer first? Shortcuts of the app wait for it. */
export const isDialogOpen = () => document.querySelector('[data-dialog]') !== null

/** The page behind stays, and closing the tab asks first. */
function StayHere() {
  useBlocker({ shouldBlockFn: () => true, enableBeforeUnload: true })
  return null
}

export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  size = 'md',
  sticky = false,
  closable = true,
}: DialogProps) {
  return (
    <Base.Root
      open={open}
      onOpenChange={(next, { reason }) => {
        if (closable && !(sticky && reason === 'escape-key')) onOpenChange(next)
      }}
      disablePointerDismissal={sticky || !closable}
    >
      <Base.Portal>
        <Base.Backdrop className={BACKDROP} />
        <Base.Popup data-dialog className={cx(PANEL, SIZES[size])}>
          {open && sticky && <StayHere />}
          <div className="flex items-start gap-4 px-5 pt-4 pb-3">
            <div className="min-w-0 flex-1">
              <Base.Title className="text-lg font-semibold">{title}</Base.Title>
              {description && <Base.Description className="mt-1 text-muted">{description}</Base.Description>}
            </div>
            {closable && <Base.Close render={<IconButton label="Close" icon={<X size={16} aria-hidden />} />} />}
          </div>
          <div className="min-h-0 overflow-y-auto px-5 pt-1 pb-5">{children}</div>
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}

/** The buttons at the end of a dialog, main action last. */
export function DialogActions({ children }: { children: ReactNode }) {
  return <div className="mt-1 flex flex-wrap justify-end gap-2">{children}</div>
}

interface ConfirmDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  /** What happens, and whether it can be undone. */
  children: ReactNode
  /** The action as a verb: "Delete project". */
  confirmLabel: string
  onConfirm: () => void
  pending?: boolean
  error?: Error | null
  cancelLabel?: string
  /** Must be typed first. For what cannot be undone. */
  typeToConfirm?: string
}

/** Asks before something is destroyed. The page closes it when the action is done. */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  children,
  confirmLabel,
  onConfirm,
  pending = false,
  error = null,
  cancelLabel = 'Cancel',
  typeToConfirm,
}: ConfirmDialogProps) {
  const [typed, setTyped] = useState('')
  const blocked = typeToConfirm !== undefined && typed.trim() !== typeToConfirm.trim()
  return (
    <AlertDialog.Root
      open={open}
      onOpenChange={onOpenChange}
      onOpenChangeComplete={(isOpen) => {
        if (!isOpen) setTyped('')
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Backdrop className={BACKDROP} />
        <AlertDialog.Popup data-dialog className={cx(PANEL, SIZES.sm, 'p-5')}>
          <form
            onSubmit={(event) => {
              event.preventDefault()
              // React also passes it on to a form around this dialog, which would be saved.
              event.stopPropagation()
              if (!blocked && !pending) onConfirm()
            }}
            className="flex min-h-0 flex-col gap-3 overflow-y-auto"
          >
            <AlertDialog.Title className="text-lg font-semibold">{title}</AlertDialog.Title>
            <AlertDialog.Description render={<div />}>{children}</AlertDialog.Description>
            {typeToConfirm !== undefined && (
              <TextField
                label={
                  <>
                    Type <span className="font-mono">{typeToConfirm}</span> to confirm
                  </>
                }
                value={typed}
                onValueChange={setTyped}
                autoComplete="off"
              />
            )}
            {error && <Banner tone="danger">{error.message}</Banner>}
            <DialogActions>
              <AlertDialog.Close render={<Button>{cancelLabel}</Button>} />
              <Button type="submit" variant="danger" disabled={blocked} loading={pending}>
                {confirmLabel}
              </Button>
            </DialogActions>
          </form>
        </AlertDialog.Popup>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  )
}
