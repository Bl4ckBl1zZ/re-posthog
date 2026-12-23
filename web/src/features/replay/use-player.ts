import { type RefObject, useEffect, useMemo, useRef, useSyncExternalStore } from 'react'

import { type Block, getSnapshots, type Recording } from './api'
import { PlayerController } from './player/controller'
import { readSnapshots } from './player/events'
import { createScreen } from './player/screen'
import { planChunks } from './player/store'

/** The player of one recording, as long as the page shows it. */
export function usePlayer(teamId: number, recording: Pick<Recording, 'id' | 'start_time' | 'end_time'>, blocks: Block[], from: number) {
  const screen: RefObject<HTMLDivElement | null> = useRef(null)
  const { id } = recording
  const start = Math.min(Date.parse(recording.start_time), ...blocks.slice(0, 1).map((block) => Date.parse(block.first_timestamp)))
  const end = Math.max(Date.parse(recording.end_time), start + 1)
  const controller = useMemo(
    () =>
      new PlayerController({
        chunks: planChunks(blocks),
        start,
        end,
        load: async (range, signal) => readSnapshots(await getSnapshots(teamId, id, range, signal)),
        createScreen: (events, onSize) => {
          if (!screen.current) throw new Error('The player is not on the page.')
          return createScreen(screen.current, events, onSize)
        },
      }),
    // A session that goes on gets longer with each look at it. That must not start it again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [teamId, id, blocks],
  )
  const state = useSyncExternalStore(controller.subscribe, controller.getState)

  useEffect(() => {
    controller.open(from)
    let frame = 0
    let last = performance.now()
    const tick = (now: number) => {
      controller.tick(now - last)
      last = now
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => {
      cancelAnimationFrame(frame)
      controller.close()
    }
    // The time in the address is only where it starts.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [controller])

  return { controller, state, screen, start: controller.start, end: controller.end }
}
