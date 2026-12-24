import type { ReactNode } from 'react'

import { ButtonAnchor } from '@/components/button'
import { cx } from '@/lib/cx'

import type { Tile } from './api'
import { widgetOf } from './names'
import { TextTile, TileFrame } from './tile'
import { hasList, Widget } from './widgets'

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
  marked?: boolean
  /** Pages of the app that can be linked to. Not on public pages. */
  teamId?: number
}

/** Every tile without an insight: a text, a button or a widget. */
export function PlainTile({ tile, actions, movable = false, marked = false, teamId }: PlainTileProps) {
  const { button_tile: button, widget, text, color } = tile
  const frame = { color, movable, marked, badge: tile.badge, ...(actions !== undefined && { actions }) }
  if (button) {
    const isOutside = !button.url.startsWith('/')
    return (
      <TileFrame {...frame} transparent={tile.transparent_background}>
        {() => (
          <div className={cx('flex h-full min-h-14 items-center px-3', button.placement === 'right' && 'justify-end', actions !== undefined && 'pr-18')}>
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
    const { name } = widgetOf(widget)
    const all = { ...frame, title: name, description: tile.show_description ? widget.description : undefined }
    // Public pages get the name and nothing else, as in PostHog.
    if (teamId !== undefined && hasList(widget.widget_type)) {
      return <Widget kind={widget.widget_type} teamId={teamId} name={name} settings={widget.config} frame={all} />
    }
    return (
      <TileFrame {...all}>
        {() => (
          <div className="flex h-full flex-col items-center justify-center p-4 text-center text-muted">
            {teamId === undefined ? (
              <p>This is only shown to people with an account.</p>
            ) : (
              <p>This server cannot show this kind of widget. It is kept with its settings.</p>
            )}
          </div>
        )}
      </TileFrame>
    )
  }
  return <TextTile body={text?.body ?? ''} {...frame} transparent={tile.transparent_background} />
}
