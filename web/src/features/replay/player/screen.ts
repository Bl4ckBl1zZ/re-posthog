import '@rrweb/replay/dist/style.css'

import { Replayer } from '@rrweb/replay'

import type { Screen, Size } from './controller'
import { forReplayer, type RawEvent } from './events'

/**
 * rrweb, in an element of the page. The recorded page is in a frame without scripts. Never turn on
 * `UNSAFE_replayCanvas`: it lets the frame run them, and recordings come from anyone.
 */
export function createScreen(root: HTMLElement, events: RawEvent[], onSize: (size: Size) => void): Screen {
  // rrweb writes into the list and its events.
  const replayer = new Replayer(forReplayer(events.map((event) => ({ ...event }))), {
    root,
    showWarning: false,
    showDebug: false,
    triggerFocus: false,
    skipInactive: false,
    mouseTail: false,
  })
  replayer.iframe.title = 'Recorded page'
  // Nothing in it can be used, so the keyboard skips it.
  replayer.iframe.tabIndex = -1
  replayer.on('resize', (size) => onSize(size as Size))
  return {
    play: (offset) => replayer.play(offset),
    pause: (offset) => replayer.pause(offset),
    setSpeed: (speed) => replayer.setConfig({ speed }),
    add: (event) => forReplayer([{ ...event }]).forEach((copy) => replayer.addEvent(copy)),
    time: () => replayer.getCurrentTime(),
    destroy: () => replayer.destroy(),
  }
}
