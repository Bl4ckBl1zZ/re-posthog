import '@rrweb/replay/dist/style.css'

import { Replayer } from '@rrweb/replay'

import { canvasPlugin } from './canvas'
import type { Screen, Size } from './controller'
import { fieldsOf, forReplayer, type RawEvent, SOURCE, TYPE } from './events'

/**
 * What the recorded page may load. It is what the app may, as both policies hold for it, and never
 * scripts, pages in it or answers to requests. Many old pages name pictures with `http:`. Our page is
 * a safe one, so browsers would refuse some of them: they are asked for with `https:` instead.
 */
const policy = (outside: boolean) => {
  const from = outside ? ' https:' : ''
  return `default-src 'none'; style-src 'unsafe-inline'${from}; img-src data: blob:${from}; font-src data:${from}; media-src data: blob:${from}${outside ? '; upgrade-insecure-requests' : ''}`
}

/** Fonts are loaded by our page, not by the recorded one, so its policy does not hold for them. */
export function isOutsideFont({ type, data }: RawEvent): boolean {
  const { source, buffer } = fieldsOf(data)
  return type === TYPE.Incremental && source === SOURCE.Font && buffer !== true
}

/**
 * rrweb, in an element of the page. The recorded page is in a frame without scripts. Never turn on
 * `UNSAFE_replayCanvas`: it lets the frame run them, and recordings come from anyone.
 *
 * With `outside`, pictures, fonts and stylesheets come from the servers of the recorded page, which
 * then learn that somebody watches it.
 */
export function createScreen(root: HTMLElement, all: RawEvent[], onSize: (size: Size) => void, outside: boolean): Screen {
  const isAllowed = (event: RawEvent) => outside || !isOutsideFont(event)
  const canvas = canvasPlugin()
  // rrweb writes into the list and its events.
  const replayer = new Replayer(forReplayer(all.filter(isAllowed).map((event) => ({ ...event }))), {
    root,
    showWarning: false,
    showDebug: false,
    triggerFocus: false,
    skipInactive: false,
    mouseTail: false,
    plugins: [canvas],
  })
  const { iframe } = replayer
  // Before rrweb writes the page into it, which it does a moment later. A policy cannot be taken
  // back, not by a new page in the same document either.
  const page = iframe.contentDocument
  if (!page) throw new Error('The browser gave no frame for the recording.')
  for (const [name, value] of [
    ['http-equiv', policy(outside)],
    ['name', 'no-referrer'],
  ] as const) {
    const meta = page.createElement('meta')
    meta.setAttribute(name, name === 'name' ? 'referrer' : 'Content-Security-Policy')
    meta.content = value
    page.head.append(meta)
  }
  iframe.title = 'Recorded page'
  // Nothing in it can be used, so the keyboard skips it.
  iframe.tabIndex = -1
  replayer.on('resize', (size) => onSize(size as Size))
  let isMuted = false
  // rrweb sets the sound of each film as it was on the page, whenever it plays one.
  const silence = () => {
    if (!isMuted) return
    for (const media of iframe.contentDocument?.querySelectorAll<HTMLMediaElement>('audio, video') ?? []) media.muted = true
  }
  return {
    play: (offset) => {
      replayer.play(offset)
      silence()
    },
    pause: (offset) => replayer.pause(offset),
    setSpeed: (speed) => replayer.setConfig({ speed }),
    setMuted: (muted) => {
      if (isMuted && !muted) {
        for (const media of iframe.contentDocument?.querySelectorAll<HTMLMediaElement>('audio, video') ?? []) media.muted = false
      }
      isMuted = muted
      silence()
    },
    add: (event) => isAllowed(event) && forReplayer([{ ...event }]).forEach((copy) => replayer.addEvent(copy)),
    time: () => replayer.getCurrentTime(),
    destroy: () => {
      canvas.destroy()
      replayer.destroy()
    },
  }
}
