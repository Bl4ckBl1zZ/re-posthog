import { Menu as Base } from '@base-ui/react/menu'
import type { ReactNode, RefObject } from 'react'

import { Kbd } from '@/components/page'
import { MenuSeparator } from '@/components/menu'
import { POPUP, POPUP_ITEM } from '@/components/popup'
import { cx } from '@/lib/cx'

import type { SqlEditorHandle } from './editor/sql-editor'

interface EditorMenuProps {
  /** Where it opens in the window. `null`: it is closed. */
  place: { x: number; y: number } | null
  onClose: () => void
  editor: RefObject<SqlEditorHandle | null>
}

/** All that the editor can do, by a right click or F1. */
export function EditorMenu({ place, onClose, editor }: EditorMenuProps) {
  const item = (label: string, keys: string, run: (handle: SqlEditorHandle) => void): ReactNode => (
    <Base.Item
      className={POPUP_ITEM}
      onClick={() => {
        // The menu gives the focus back when it closes, so what needs it comes after that.
        setTimeout(() => {
          if (editor.current) run(editor.current)
        }, 0)
      }}
    >
      <span className="flex flex-1 items-center justify-between gap-6">
        {label} <Kbd>{keys}</Kbd>
      </span>
    </Base.Item>
  )
  const anchor = place && { getBoundingClientRect: () => DOMRect.fromRect({ x: place.x, y: place.y, width: 0, height: 0 }) }
  return (
    <Base.Root open={place !== null} onOpenChange={(open) => !open && onClose()}>
      <Base.Portal>
        <Base.Positioner anchor={anchor} align="start" side="bottom" className="z-50">
          <Base.Popup aria-label="Commands of the editor" finalFocus={false} className={cx(POPUP, 'min-w-72 p-1')}>
            {item('Run query at cursor', 'Ctrl ↵', (handle) => handle.run())}
            {item('Run innermost subquery at cursor', 'Ctrl ⇧ ↵', (handle) => handle.runInner())}
            <MenuSeparator />
            {item('Format document', '⇧ Alt F', (handle) => handle.format())}
            {item('Toggle comment', 'Ctrl /', (handle) => handle.toggleComment())}
            <MenuSeparator />
            {item('Find', 'Ctrl F', (handle) => handle.find())}
            {item('Replace', 'Ctrl H', (handle) => handle.replace())}
            {item('Select all', 'Ctrl A', (handle) => handle.selectAll())}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
