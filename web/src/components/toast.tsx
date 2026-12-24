import { Toast as Base } from '@base-ui/react/toast'
import { CircleAlert, CircleCheck, X } from 'lucide-react'

const manager = Base.createToastManager()

/** Short news about something the user just did. Can be called from anywhere. */
export const toast = {
  success: (title: string, description?: string) =>
    manager.add({ title, type: 'success', ...(description !== undefined && { description }) }),
  /** With a button that takes it back. Stays longer, as someone has to read it first. */
  undoable: (title: string, undo: () => void) => {
    const onClick = () => {
      manager.close(id)
      undo()
    }
    const id = manager.add({ title, type: 'success', timeout: 10_000, actionProps: { children: 'Undo', onClick } })
  },
  /** The same for an action on the server: says so when it was taken back, or when that failed. */
  undo: (message: string, undo: () => Promise<unknown>): void => {
    toast.undoable(message, () => {
      undo().then(
        () => toast.success('Undone'),
        (error: unknown) => toast.error('This could not be undone', error instanceof Error ? error.message : undefined),
      )
    })
  },
  /**
   * Stays longer. Not `priority: 'high'`: that hides the toast from screen readers, while its button can
   * still get focus.
   */
  error: (title: string, description?: string) =>
    manager.add({
      title,
      type: 'error',
      timeout: 10_000,
      ...(description !== undefined && { description }),
    }),
}

function List() {
  const { toasts } = Base.useToastManager()
  return toasts.map((item) => (
    <Base.Root
      key={item.id}
      toast={item}
      swipeDirection={['right', 'down']}
      className="mt-2 rounded-lg border border-line bg-raised shadow-popup transition-opacity data-ending-style:opacity-0 data-limited:hidden data-starting-style:opacity-0"
    >
      <Base.Content className="flex items-start gap-2.5 p-3">
        {item.type === 'error' ? (
          <CircleAlert size={16} className="mt-0.5 shrink-0 text-danger" aria-hidden />
        ) : (
          <CircleCheck size={16} className="mt-0.5 shrink-0 text-success" aria-hidden />
        )}
        <div className="min-w-0 flex-1">
          <Base.Title className="font-medium" />
          <Base.Description className="text-muted" />
        </div>
        <Base.Action className="rounded-sm px-1 font-medium text-accent hover:underline" />
        <Base.Close aria-label="Dismiss" className="rounded-sm p-0.5 text-muted hover:text-text">
          <X size={14} aria-hidden />
        </Base.Close>
      </Base.Content>
    </Base.Root>
  ))
}

export function Toaster() {
  return (
    <Base.Provider toastManager={manager} timeout={5000}>
      <Base.Portal>
        <Base.Viewport className="fixed right-4 bottom-4 z-50 flex w-88 max-w-[calc(100vw-2rem)] flex-col">
          <List />
        </Base.Viewport>
      </Base.Portal>
    </Base.Provider>
  )
}
