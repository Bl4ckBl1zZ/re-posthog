import { type RefObject, useEffect, useMemo, useRef, useSyncExternalStore } from 'react'

import type { Block, Recording } from './api'
import { PlayerController } from './player/controller'
import { newRoom, readSnapshots } from './player/events'
import { allowsOutside, useOutside } from './player/outside'
import { createScreen } from './player/screen'
import { planChunks } from './player/store'
import { preferences } from './preferences'

type LoadSnapshots = (range: { start: number | null; end: number | null }, signal: AbortSignal) => Promise<string>

/** The player of one recording, as long as the page shows it. `blocks` must be the same list until it is another recording. */
export function usePlayer(getSnapshots: LoadSnapshots, recording: Pick<Recording, 'start_time' | 'end_time'>, blocks: Block[], from: number) {
  const screen: RefObject<HTMLDivElement | null> = useRef(null)
  const start = Math.min(Date.parse(recording.start_time), ...blocks.slice(0, 1).map((block) => Date.parse(block.first_timestamp)))
  const end = Math.max(Date.parse(recording.end_time), start + 1)
  const controller = useMemo(
    () => {
      const room = newRoom()
      return new PlayerController({
        chunks: planChunks(blocks),
        start,
        end,
        load: async (range, signal) => readSnapshots(await getSnapshots(range, signal), room),
        speed: preferences().speed,
        skips: preferences().skips,
        isMuted: preferences().isMuted,
        createScreen: (events, onSize) => {
          if (!screen.current) throw new Error('The player is not on the page.')
          return createScreen(screen.current, events, onSize, allowsOutside())
        },
      })
    },
    // A session that goes on gets longer with each look at it. That must not start it again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [blocks],
  )
  const state = useSyncExternalStore(controller.subscribe, controller.getState)

  useEffect(() => {
    controller.open(from)
    controller.play()
    let frame = 0
    let last = performance.now()
    const tick = (now: number) => {
      controller.tick(now - last)
      last = now
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    // Browsers stop drawing a tab that nobody sees. It goes on where it was.
    let wasPlaying = false
    const onVisibility = () => {
      if (document.hidden) {
        wasPlaying = controller.getState().isPlaying
        if (wasPlaying) controller.pause()
      } else if (wasPlaying) {
        wasPlaying = false
        controller.play()
      }
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      document.removeEventListener('visibilitychange', onVisibility)
      cancelAnimationFrame(frame)
      controller.close()
    }
    // The time in the address is only where it starts.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [controller])

  const outside = useOutside()
  const shown = useRef(outside)
  useEffect(() => {
    if (shown.current === outside) return
    shown.current = outside
    controller.redraw()
  }, [controller, outside])

  return { controller, state, screen, start: controller.start, end: controller.end }
}
