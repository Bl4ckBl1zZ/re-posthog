import { Fragment, useState } from 'react'

import { showKeys, useShortcut, useShortcuts } from '@/lib/shortcuts'

import { Dialog } from './dialog'
import { Kbd } from './page'

/** Every shortcut that works on the open page. Once in the frame: `?` opens it. */
export function ShortcutHelp() {
  const [open, setOpen] = useState(false)
  const groups = useShortcuts()
  useShortcut('?', 'Show all shortcuts', () => setOpen(true), { group: 'Everywhere' })
  return (
    <Dialog open={open} onOpenChange={setOpen} title="Keyboard shortcuts">
      <div className="flex flex-col gap-4">
        {[...groups].map(([group, shortcuts]) => (
          <section key={group}>
            <h3 className="pb-1 text-xs font-medium text-muted">{group}</h3>
            <dl>
              {shortcuts.map(({ keys, label }) => (
                <div key={keys} className="flex min-h-7 items-center justify-between gap-4">
                  <dt>{label}</dt>
                  <dd className="flex shrink-0 items-center gap-1">
                    {showKeys(keys).map((stroke, index) => (
                      <Fragment key={index}>
                        {index > 0 && <span className="text-xs text-muted">then</span>}
                        {stroke.map((key) => (
                          <Kbd key={key}>{key}</Kbd>
                        ))}
                      </Fragment>
                    ))}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  )
}
