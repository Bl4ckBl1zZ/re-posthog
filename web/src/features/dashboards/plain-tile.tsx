import type { ReactNode } from 'react'

import { ButtonAnchor } from '@/components/button'
import { cx } from '@/lib/cx'

import type { Tile } from './api'
import { widgetOf } from './names'
import { TextTile, TileFrame } from './tile'

/**
 * Only addresses that cannot run anything, and paths of this site. Browsers read `//` and `/\` as
 * another site.
 */
function hrefOf(url: string): string | undefined {
  return /^https?:\/\//i.test(url) || /^\/(?![/\\])/.test(url) ? url : undefined
}

interface PlainTileProps {
  tile: Tile
  actions?: ReactNode
  movable?: boolean
  /** Pages of the app that can be linked to. Not on public pages. */
  teamId?: number
}

/** Every tile without an insight: a text, a button or a widget. */
export function PlainTile({ tile, actions, movable = false, teamId }: PlainTileProps) {
  const { button_tile: button, widget, text, color } = tile
  const frame = { color, movable, ...(actions !== undefined && { actions }) }
  if (button) {
    const isOutside = !button.url.startsWith('/')
    return (
      <TileFrame {...frame}>
        {() => (
          <div className={cx('flex h-full min-h-14 items-center px-3', button.placement === 'right' && 'justify-end', actions !== undefined && !movable && 'pr-10')}>
            <ButtonAnchor
              href={hrefOf(button.url)}
              variant={button.style === 'secondary' ? 'secondary' : 'primary'}
              {...(isOutside && { target: '_blank', rel: 'noopener noreferrer' })}
            >
              {button.text}
            </ButtonAnchor>
          </div>
        )}
      </TileFrame>
    )
  }
  if (widget) {
    const { name, page } = widgetOf(widget)
    return (
      <TileFrame {...frame} title={name} description={tile.show_description ? widget.description : undefined}>
        {() => (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-4 text-center text-muted">
            {teamId === undefined ? (
              <p>This is only shown to people with an account.</p>
            ) : page === undefined ? (
              <p>This server cannot show this kind of tile.</p>
            ) : (
              <>
                <p>Lists like this are not shown on dashboards yet. They have a page of their own.</p>
                <ButtonAnchor href={`/project/${teamId}/${page}`}>Open {name}</ButtonAnchor>
              </>
            )}
          </div>
        )}
      </TileFrame>
    )
  }
  return <TextTile body={text?.body ?? ''} {...frame} />
}
