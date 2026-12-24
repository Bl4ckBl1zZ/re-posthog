import { type CSSProperties, type ReactNode, useRef } from 'react'

import { ResizeHandle } from '@/app/resize-handle'
import { useWidth } from '@/charts/core/hooks'
import { useStored } from '@/lib/stored'

const MIN = 320
const MAX = 900
const isWidth = (value: unknown) => (typeof value === 'number' && value >= MIN && value <= MAX ? value : undefined)

interface EditorShellProps {
  /** Left of the result, or above it on a phone. `null` while somebody only looks. */
  editor: ReactNode | null
  children: ReactNode
}

/** The settings beside the result. The line between them can be dragged, and this browser remembers where it was. */
export function EditorShell({ editor, children }: EditorShellProps) {
  const [width, setWidth] = useStored('insight-editor-width', isWidth, 0)
  const box = useRef<HTMLDivElement>(null)
  const shown = useWidth(box)
  if (editor === null) return <div className="flex min-w-0 flex-col gap-4">{children}</div>
  return (
    <div className="flex min-w-0 flex-col gap-4 lg:flex-row lg:items-start">
      <div
        ref={box}
        className="relative w-full min-w-0 shrink-0 lg:w-(--editor)"
        style={{ '--editor': width > 0 ? `min(${width}px, 60%)` : 'max(min(30%, 600px), 420px)' } as CSSProperties}
      >
        {editor}
        <div className="absolute inset-y-0 -right-2 hidden w-0 lg:block">
          <ResizeHandle label="Width of the settings" side="right" width={shown} min={MIN} max={MAX} onResize={setWidth} onClose={() => setWidth(0)} />
        </div>
      </div>
      <div className="flex w-full min-w-0 flex-1 flex-col gap-4 lg:sticky lg:top-16">{children}</div>
    </div>
  )
}
