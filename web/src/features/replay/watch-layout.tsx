import { PanelLeftOpen } from 'lucide-react'
import { type ReactNode, useRef } from 'react'

import { Button, IconButton } from '@/components/button'
import { cx } from '@/lib/cx'

import { setPreferences, usePreferences } from './preferences'
import { ResizeHandle } from './resize-handle'
import { useWidth } from './use-width'

/** Narrower than this, the list goes below the player. */
const NARROW = 900
const MIN = 240

interface WatchLayoutProps {
  list: ReactNode
  children: ReactNode
  /** On a page of something else, where it must not take the whole window. */
  embedded?: boolean
}

/** The list at the left and what is open at the right. The edge between them can be moved. */
export function WatchLayout({ list, children, embedded = false }: WatchLayoutProps) {
  const box = useRef<HTMLDivElement>(null)
  const width = useWidth(box)
  const { listWidth, isListOpen } = usePreferences()
  const isNarrow = width > 0 && width < NARROW
  if (isNarrow) {
    return (
      <div ref={box} className="flex flex-col gap-2">
        <div className="h-[75dvh] min-h-96 overflow-hidden rounded-lg border border-line">{children}</div>
        {isListOpen ? (
          <div className="h-[75dvh]">{list}</div>
        ) : (
          <Button icon={<PanelLeftOpen size={14} aria-hidden />} onClick={() => setPreferences({ isListOpen: true })}>
            Show the list
          </Button>
        )}
      </div>
    )
  }
  return (
    <div ref={box} className={cx('flex min-h-128', embedded ? 'h-[min(48rem,85dvh)]' : 'h-[calc(100dvh-8.5rem)]')}>
      {isListOpen ? (
        <>
          <div className="min-h-0 max-w-1/2 shrink-0" style={{ width: Math.max(MIN, listWidth) }}>
            {list}
          </div>
          <ResizeHandle
            label="Width of the list"
            direction="right"
            size={listWidth}
            min={MIN}
            max={() => width / 2}
            closesBelow={100}
            onClose={() => setPreferences({ isListOpen: false })}
            onChange={(next) => setPreferences({ listWidth: next })}
          />
        </>
      ) : (
        <div className="mr-2 flex w-8 shrink-0 flex-col items-center rounded-lg border border-line bg-surface py-1">
          <IconButton size="sm" label="Show the list (T)" icon={<PanelLeftOpen size={14} aria-hidden />} onClick={() => setPreferences({ isListOpen: true })} />
        </div>
      )}
      <div className="min-h-0 min-w-0 flex-1 overflow-hidden rounded-lg border border-line bg-surface">{children}</div>
    </div>
  )
}

export const toggleList = (isOpen: boolean) => setPreferences({ isListOpen: !isOpen })
