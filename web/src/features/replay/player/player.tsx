import { ImageOff, Images, LoaderCircle, Maximize, Minimize, Pause, Play, RotateCcw, SkipForward } from 'lucide-react'
import { type ReactNode, type RefObject, useEffect, useRef, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { CONTROL } from '@/components/field'
import { cx } from '@/lib/cx'

import { formatClock } from '../format'
import type { PlayerController, PlayerState } from './controller'
import { setOutside, useOutside } from './outside'
import { type Marker, Timeline } from './timeline'

const SPEEDS = [0.5, 1, 1.5, 2, 4, 8, 16]

interface PlayerProps {
  controller: PlayerController
  state: PlayerState
  /** rrweb draws into it. */
  screen: RefObject<HTMLDivElement | null>
  start: number
  end: number
  markers: readonly Marker[]
}

/** What has its own use for the keys. */
const isTyping = (target: EventTarget | null) =>
  target instanceof Element && target.closest('input,textarea,select,button,a,[contenteditable],[role=dialog],[role=menu]') !== null

export function Player({ controller, state, screen, start, end, markers }: PlayerProps) {
  const root = useRef<HTMLElement>(null)
  const isFull = useFullScreen()
  const outside = useOutside()
  const toggleFull = () => {
    if (document.fullscreenElement) void document.exitFullscreen()
    else void root.current?.requestFullscreen().catch(() => undefined)
  }

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.metaKey || event.altKey || isTyping(event.target)) return
      const { time } = controller.getState()
      if (event.key === ' ') controller.toggle()
      else if (event.key === 'ArrowLeft') controller.seek(time - 5000)
      else if (event.key === 'ArrowRight') controller.seek(time + 5000)
      else if (event.key === 'f') toggleFull()
      else return
      event.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [controller])

  const { isPlaying, isEnded, time, speed, skips } = state
  return (
    <section ref={root} aria-label="Player" className="flex min-w-0 flex-col overflow-hidden rounded-lg border border-line bg-surface">
      <Stage state={state} screen={screen} controller={controller} isFull={isFull} />
      <div className="flex flex-col gap-1 border-t border-line px-3 py-2">
        <Timeline state={state} start={start} end={end} markers={markers} onSeek={(next) => controller.seek(next)} />
        <div className="flex flex-wrap items-center gap-2">
          <IconButton
            label={isPlaying ? 'Pause' : isEnded ? 'Play again' : 'Play'}
            variant="secondary"
            icon={
              isPlaying ? <Pause size={16} aria-hidden /> : isEnded ? <RotateCcw size={16} aria-hidden /> : <Play size={16} aria-hidden />
            }
            onClick={controller.toggle}
          />
          <span className="text-muted tabular-nums">
            {formatClock((time - start) / 1000)} / {formatClock((end - start) / 1000)}
          </span>
          <span className="flex-1" />
          <Button
            variant="ghost"
            size="sm"
            icon={<SkipForward size={14} aria-hidden />}
            aria-pressed={skips}
            onClick={() => controller.setSkips(!skips)}
          >
            {skips ? 'Skips inactivity' : 'Shows inactivity'}
          </Button>
          <IconButton
            label={outside ? 'Block pictures and fonts from other servers' : 'Load pictures and fonts from other servers'}
            icon={outside ? <Images size={16} aria-hidden /> : <ImageOff size={16} aria-hidden />}
            onClick={() => setOutside(!outside)}
          />
          {/* A native one, since popups of the page are not visible in full screen. */}
          <select
            aria-label="Speed"
            value={speed}
            onChange={(event) => controller.setSpeed(Number(event.target.value))}
            className={cx(CONTROL, 'h-7 px-1.5 text-xs')}
          >
            {SPEEDS.map((value) => (
              <option key={value} value={value}>
                {value}×
              </option>
            ))}
          </select>
          <IconButton
            label={isFull ? 'Leave full screen' : 'Full screen'}
            icon={isFull ? <Minimize size={16} aria-hidden /> : <Maximize size={16} aria-hidden />}
            onClick={toggleFull}
          />
        </div>
      </div>
    </section>
  )
}

function useFullScreen() {
  const [isFull, setIsFull] = useState(false)
  useEffect(() => {
    const update = () => setIsFull(document.fullscreenElement !== null)
    document.addEventListener('fullscreenchange', update)
    return () => document.removeEventListener('fullscreenchange', update)
  }, [])
  return isFull
}

interface StageProps {
  state: PlayerState
  screen: RefObject<HTMLDivElement | null>
  controller: PlayerController
  isFull: boolean
}

/** The recorded window, made to fit. */
function Stage({ state, screen, controller, isFull }: StageProps) {
  const box = useRef<HTMLDivElement>(null)
  const [space, setSpace] = useState({ width: 0, height: 0 })
  useEffect(() => {
    const element = box.current
    if (!element) return
    const observer = new ResizeObserver(() => setSpace({ width: element.clientWidth, height: element.clientHeight }))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  const { size, isWaiting, isBlank, isPlaying, error } = state
  const { width, height } = size ?? { width: 1280, height: 720 }
  const scale = Math.min(space.width / width, space.height / height, 1.5) || 0
  return (
    <div
      ref={box}
      className={cx('relative overflow-hidden bg-sunken', isFull ? 'min-h-0 flex-1' : 'h-64 sm:h-[min(60dvh,40rem)]')}
      onClick={controller.toggle}
    >
      <div
        ref={screen}
        className="absolute top-1/2 left-1/2 origin-center bg-surface"
        style={{ width, height, transform: `translate(-50%, -50%) scale(${scale})`, visibility: size ? 'visible' : 'hidden' }}
      />
      {error ? (
        <Cover>
          <div role="alert" className="flex flex-col items-center gap-2">
            <p>{error.message}</p>
            <Button
              onClick={(event) => {
                event.stopPropagation()
                controller.retry()
              }}
            >
              Try again
            </Button>
          </div>
        </Cover>
      ) : isBlank ? (
        <Cover>There is no picture of the page at this time.</Cover>
      ) : (
        isWaiting && (
          <Cover>
            <span role="status" className="flex items-center gap-2">
              <LoaderCircle size={16} className="animate-spin" aria-hidden /> Loading…
            </span>
          </Cover>
        )
      )}
      {!error && !isWaiting && !isBlank && !isPlaying && (
        <div aria-hidden className="absolute inset-0 flex items-center justify-center">
          <span className="rounded-full bg-solid p-4 text-on-solid shadow-popup">
            {state.isEnded ? <RotateCcw size={24} /> : <Play size={24} />}
          </span>
        </div>
      )}
    </div>
  )
}

function Cover({ children }: { children: ReactNode }) {
  return (
    <div className="absolute inset-0 flex items-center justify-center p-4 text-center">
      <div className="rounded-md bg-raised px-4 py-3 shadow-popup">{children}</div>
    </div>
  )
}
