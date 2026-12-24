import './dashboards.css'

import { type CSSProperties, type ReactNode, useState } from 'react'
import { type EventCallback, GridLayout, horizontalCompactor, noCompactor, useContainerWidth, verticalCompactor } from 'react-grid-layout'

import type { Compaction } from './api'
import { COLUMNS, GAP, heightOf, inOrder, type Placed, ROW_HEIGHT } from './layout'

/** Narrower than this, tiles stand below each other. */
const NARROW = 720
/** What is there to be used or selected does not move the tile. */
const NOT_BY = 'a,button,input,textarea,select,table,p,li,h2,h3,h4,[role=heading],[role=textbox],[contenteditable=true]'

const COMPACTORS = { vertical: verticalCompactor, horizontal: horizontalCompactor, stable: noCompactor }

interface TileGridProps {
  places: readonly Placed[]
  /** Lets people drag and resize. Not on narrow screens, where the order is that of the wide one. */
  editing?: boolean
  gap?: number
  compaction?: Compaction
  /** Called once, when a tile was let go. */
  onChange?: (places: Placed[]) => void
  onStart?: () => void
  /** The name of the grid, so that tiles can be dragged from one to another. */
  transfer?: string | undefined
  children: (id: number) => ReactNode
}

export function TileGrid({ places, editing = false, gap = GAP, compaction = 'vertical', onChange, onStart, transfer, children }: TileGridProps) {
  const { width, mounted, containerRef } = useContainerWidth()
  const isNarrow = width < NARROW
  const canMove = editing && !isNarrow
  const compactor = COMPACTORS[compaction]
  /**
   * The height at the start of a drag. At the end of the page, a grid that gets lower would move the page below the
   * mouse, the tile would follow, and so on until it is as small as it can be. One that gets higher would move the
   * other grids away from a tile that is dragged to them.
   */
  const [held, setHeld] = useState<CSSProperties>()
  const start = (style: 'height' | 'minHeight') => {
    setHeld({ [style]: containerRef.current?.offsetHeight })
    onStart?.()
  }
  const stop: EventCallback = (layout) => {
    setHeld(undefined)
    if (canMove) onChange?.(compactor.compact(layout, COLUMNS).map(({ i, x, y, w, h }) => ({ id: Number(i), x, y, w, h })))
  }
  return (
    <div ref={containerRef} className="dashboard-grid" data-editing={canMove || undefined} style={held}>
      {!mounted ? null : isNarrow ? (
        <div className="flex flex-col" style={{ gap }}>
          {inOrder(places).map(({ id, h }) => (
            // The lowest tiles are for one line of text, which can take several here.
            <div key={id} data-tile={id} {...(h > 1 && { style: { height: heightOf(h, gap) } })}>
              {children(id)}
            </div>
          ))}
        </div>
      ) : (
        <GridLayout
          width={width}
          layout={places.map(({ id, ...box }) => ({ i: String(id), ...box, minW: 2, minH: 1 }))}
          gridConfig={{ cols: COLUMNS, rowHeight: ROW_HEIGHT, margin: [gap, gap], containerPadding: [0, 0] }}
          dragConfig={{ enabled: canMove, bounded: false, handle: '.dashboard-tile-handle', cancel: NOT_BY }}
          resizeConfig={{ enabled: canMove, handles: ['s', 'e', 'se', 'w', 'sw'] }}
          compactor={compactor}
          onDragStart={() => start(transfer === undefined ? 'minHeight' : 'height')}
          onResizeStart={() => start('minHeight')}
          onDragStop={stop}
          onResizeStop={stop}
          {...(transfer !== undefined && canMove && { transferConfig: { gridId: transfer } })}
        >
          {inOrder(places).map(({ id }) => (
            <div key={id} data-tile={id}>
              {children(id)}
            </div>
          ))}
        </GridLayout>
      )}
    </div>
  )
}
