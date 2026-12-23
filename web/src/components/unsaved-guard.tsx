import { useBlocker } from '@tanstack/react-router'

import { ConfirmDialog } from './dialog'

/** Asks before edits are lost, also when the tab is closed. Put it next to the form. */
export function UnsavedGuard({ when }: { when: boolean }) {
  const blocker = useBlocker({
    // Filters and tabs in the address of the same page lose nothing.
    shouldBlockFn: ({ current, next }) => when && current.pathname !== next.pathname,
    enableBeforeUnload: () => when,
    withResolver: true,
  })
  return (
    <ConfirmDialog
      open={blocker.status === 'blocked'}
      onOpenChange={(open) => !open && blocker.reset?.()}
      title="Leave without saving?"
      cancelLabel="Stay"
      confirmLabel="Leave without saving"
      onConfirm={() => blocker.proceed?.()}
    >
      What you changed on this page is lost.
    </ConfirmDialog>
  )
}
