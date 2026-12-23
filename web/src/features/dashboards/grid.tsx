import './dashboards.css'

import type { ReactNode } from 'react'
import { GridLayout, useContainerWidth } from 'react-grid-layout'

import { COLUMNS, GAP, heightOf, inOrder, type Placed, ROW_HEIGHT } from './layout'

/** Narrower than this, tiles stand below each other. */
const NARROW = 720

interface TileGridProps {
  places: readonly Placed[]
  /** Lets people drag and resize. Not on narrow screens, where the order is that of the wide one. */
  editing?: boolean
  onChange?: (places: Placed[]) => void
  children: (id: number) => ReactNode
}

export function TileGrid({ places, editing = false, onChange, children }: TileGridProps) {
  const { width, mounted, containerRef } = useContainerWidth()
  const isNarrow = width < NARROW
  const canMove = editing && !isNarrow
  return (
    // The page must not get shorter while the last tile is made smaller: it would scroll under the pointer.
    <div ref={containerRef} className={canMove ? 'dashboard-grid pb-[60vh]' : 'dashboard-grid'} data-editing={canMove || undefined}>
      {!mounted ? null : isNarrow ? (
        <div className="flex flex-col gap-4">
          {inOrder(places).map(({ id, h }) => (
            // The lowest tiles are for one line of text, which can take several here.
            <div key={id} {...(h > 1 && { style: { height: heightOf(h) } })}>
              {children(id)}
            </div>
          ))}
        </div>
      ) : (
        <GridLayout
          width={width}
          layout={places.map(({ id, ...box }) => ({ i: String(id), ...box, minW: 2, minH: 1 }))}
          gridConfig={{ cols: COLUMNS, rowHeight: ROW_HEIGHT, margin: [GAP, GAP], containerPadding: [0, 0] }}
          dragConfig={{ enabled: canMove, handle: '.dashboard-tile-handle', cancel: 'button,a,input' }}
          resizeConfig={{ enabled: canMove, handles: ['se'] }}
          onLayoutChange={(layout) => {
            // Also called after the first drawing, when nobody has moved anything.
            if (canMove) onChange?.(layout.map(({ i, x, y, w, h }) => ({ id: Number(i), x, y, w, h })))
          }}
        >
          {inOrder(places).map(({ id }) => (
            <div key={id}>{children(id)}</div>
          ))}
        </GridLayout>
      )}
    </div>
  )
}
