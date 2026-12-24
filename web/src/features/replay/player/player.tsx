import {
  ChevronFirst,
  FastForward,
  ImageOff,
  Images,
  LoaderCircle,
  Maximize,
  Minimize,
  Pause,
  Play,
  RotateCcw,
  StepForward,
  Volume2,
  VolumeX,
} from 'lucide-react'
import { type ReactNode, type RefObject, useEffect, useRef, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { CONTROL } from '@/components/field'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'

import { CLOCK_LABELS, formatClock, formatMoment } from '../format'
import { CLOCKS, setPreferences, usePreferences } from '../preferences'
import type { PlayerController, PlayerState } from './controller'
import { useKeys } from './keys'
import { setOutside, useOutside } from './outside'
import { type Marker, Timeline } from './timeline'

/** The keys 0 to 7 choose them. */
export const SPEEDS = [0.5, 1, 1.5, 2, 3, 4, 8, 16]
/** How far the arrows go at normal speed. */
const STEP = 10_000
/** Before the next recording starts by itself. */
const PAUSE = 3

export interface Next {
  /** What it is, such as the name of the person. */
  label?: string | undefined
  run: () => void
}

interface PlayerProps {
  controller: PlayerController
  state: PlayerState
  /** rrweb draws into it. */
  screen: RefObject<HTMLDivElement | null>
  start: number
  end: number
  markers: readonly Marker[]
  /** Time zone of the device that was recorded. */
  zone?: string | undefined
  /** What stands above the picture. */
  bar?: ReactNode
  /** Between the picture and the controls, such as a box for a comment. */
  drawer?: ReactNode
  /** Before the speed, for developers. */
  inspect?: ReactNode
  /** Buttons before the one for the full screen. */
  tools?: ReactNode
  next?: Next | undefined
  /** Keys of the page around it. */
  keys?: Record<string, (() => void) | undefined>
  /** The tools of the browser can look into the recorded page, so a click does not play it. */
  isInspecting?: boolean
  /** Takes the height of its place, and has no frame of its own. */
  fills?: boolean
  /** Only the picture, as on a screen on the wall. */
  isBare?: boolean
}

export function Player(props: PlayerProps) {
  const { controller, state, screen, start, end, markers, zone, bar, drawer, inspect, tools, next, keys, isInspecting = false, fills = false, isBare = false } = props
  const root = useRef<HTMLElement>(null)
  const isFull = useFullScreen()
  const outside = useOutside()
  const { clock, floats } = usePreferences()
  const toggleFull = () => {
    if (document.fullscreenElement) void document.exitFullscreen()
    else void root.current?.requestFullscreen().catch(() => undefined)
  }
  const { isPlaying, isEnded, time, speed, skips, isMuted } = state
  const jump = (by: number) => controller.seek(controller.getState().time + by)
  const step = STEP * Math.max(1, speed)
  const setSpeed = (value: number) => {
    controller.setSpeed(value)
    setPreferences({ speed: value })
  }
  const setMuted = (muted: boolean) => {
    controller.setMuted(muted)
    setPreferences({ isMuted: muted })
  }
  const speedKeys = Object.fromEntries(SPEEDS.map((value, index) => [String(index), () => setSpeed(value)]))
  useKeys(root, {
    ' ': controller.toggle,
    f: toggleFull,
    m: () => setMuted(!controller.getState().isMuted),
    n: next?.run,
    ArrowLeft: () => jump(-step),
    ArrowRight: () => jump(step),
    'alt+ArrowLeft': () => jump(-1000),
    'alt+ArrowRight': () => jump(1000),
    ...speedKeys,
    ...keys,
  })
  const seconds = Math.round(step / 1000)
  return (
    <section
      ref={root}
      aria-label="Player"
      className={cx(
        'group/player relative flex min-w-0 flex-col overflow-hidden bg-surface',
        fills || isFull ? 'h-full min-h-0 flex-1' : 'rounded-lg border border-line',
      )}
    >
      {!isFull && bar}
      <Stage state={state} screen={screen} controller={controller} fills={fills || isFull} isInspecting={isInspecting} next={next} />
      {!isFull && drawer}
      <div
        data-floats={floats || undefined}
        className={cx(
          '@container flex flex-col gap-1 border-t border-line px-3 py-2',
          isBare && 'hidden',
          // A finger cannot point at something without pressing it, so on touch screens they stay.
          floats &&
            'absolute inset-x-0 bottom-0 z-10 bg-surface transition-opacity pointer-fine:opacity-0 pointer-fine:group-hover/player:opacity-100 pointer-fine:focus-within:opacity-100',
        )}
      >
        <Timeline state={state} start={start} end={end} markers={markers} onSeek={(to) => controller.seek(to)} />
        <div className="flex flex-wrap items-center gap-x-1 gap-y-2">
          <IconButton label="Go to start" size="sm" icon={<ChevronFirst size={16} aria-hidden />} onClick={() => controller.seek(start)} />
          <JumpButton label={`Back ${seconds} seconds (←)`} text={`−${seconds}`} onClick={() => jump(-step)} />
          <IconButton
            label={isPlaying ? 'Pause (space)' : isEnded ? 'Play again (space)' : 'Play (space)'}
            variant="secondary"
            icon={
              isPlaying ? <Pause size={16} aria-hidden /> : isEnded ? <RotateCcw size={16} aria-hidden /> : <Play size={16} aria-hidden />
            }
            onClick={controller.toggle}
          />
          <JumpButton label={`Forward ${seconds} seconds (→)`} text={`+${seconds}`} onClick={() => jump(step)} />
          {next && (
            <IconButton
              label={next.label ? `Next: ${next.label} (N)` : 'Next recording (N)'}
              size="sm"
              icon={<StepForward size={16} aria-hidden />}
              onClick={next.run}
            />
          )}
          <IconButton
            label={isMuted ? 'Sound on (M)' : 'Sound off (M)'}
            size="sm"
            icon={isMuted ? <VolumeX size={16} aria-hidden /> : <Volume2 size={16} aria-hidden />}
            onClick={() => setMuted(!isMuted)}
          />
          <Tooltip content={`${CLOCK_LABELS[clock]} time. Click to change`}>
            <button
              type="button"
              onClick={() => setPreferences({ clock: CLOCKS[(CLOCKS.indexOf(clock) + 1) % CLOCKS.length] ?? 'relative' })}
              className="rounded-sm px-1 text-muted tabular-nums hover:bg-sunken hover:text-text"
            >
              <span className="sr-only">Time: </span>
              {formatMoment(time, start, clock, zone)} / {formatMoment(end, start, clock, zone)}
            </button>
          </Tooltip>
          <span className="flex-1" />
          {inspect}
          {/* A native one, since popups of the page are not visible in full screen. */}
          <select
            aria-label="Speed"
            title="Speed (0 to 7)"
            value={speed}
            onChange={(event) => {
              setSpeed(Number(event.target.value))
              // So that the keys are for the player again.
              event.target.blur()
            }}
            className={cx(CONTROL, 'h-7 max-w-32 px-1.5 text-xs')}
          >
            {SPEEDS.map((value) => (
              <option key={value} value={value}>
                {`${value}× (${formatClock((end - start) / 1000 / value)})`}
              </option>
            ))}
          </select>
          <Button
            size="sm"
            variant={skips ? 'secondary' : 'ghost'}
            aria-pressed={skips}
            aria-label="Skip inactivity"
            title={skips ? 'Skips inactivity. Click to play it' : 'Skip inactivity'}
            icon={<FastForward size={14} aria-hidden />}
            onClick={() => {
              controller.setSkips(!skips)
              setPreferences({ skips: !skips })
            }}
          >
            {/* Without the text, all controls stay on one line beside the inspector. */}
            <span className={inspect ? '@max-4xl:hidden' : '@max-2xl:hidden'}>Skip inactivity</span>
          </Button>
          <IconButton
            label={outside ? 'Block pictures, fonts and styles from other servers' : 'Load pictures, fonts and styles from other servers'}
            size="sm"
            icon={outside ? <Images size={16} aria-hidden /> : <ImageOff size={16} aria-hidden />}
            onClick={() => setOutside(!outside)}
          />
          {tools}
          <IconButton
            label={isFull ? 'Leave full screen (F)' : 'Full screen (F)'}
            size="sm"
            icon={isFull ? <Minimize size={16} aria-hidden /> : <Maximize size={16} aria-hidden />}
            onClick={toggleFull}
          />
        </div>
      </div>
    </section>
  )
}

function JumpButton({ label, text, onClick }: { label: string; text: string; onClick: () => void }) {
  return (
    <Tooltip content={label}>
      <button
        type="button"
        aria-label={label}
        onClick={onClick}
        className="h-7 min-w-7 rounded-md px-1 text-xs font-medium text-muted tabular-nums select-none hover:bg-sunken hover:text-text"
      >
        {text}
      </button>
    </Tooltip>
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
  fills: boolean
  isInspecting: boolean
  next: Next | undefined
}

/** The recorded window, made to fit. */
function Stage({ state, screen, controller, fills, isInspecting, next }: StageProps) {
  const box = useRef<HTMLDivElement>(null)
  const [space, setSpace] = useState({ width: 0, height: 0 })
  useEffect(() => {
    const element = box.current
    if (!element) return
    const observer = new ResizeObserver(() => setSpace({ width: element.clientWidth, height: element.clientHeight }))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  const { size, isWaiting, isBlank, isPlaying, isEnded, error } = state
  const { width, height } = size ?? { width: 1280, height: 720 }
  const scale = Math.min(space.width / width, space.height / height, 1.5) || 0
  const { autoplay } = usePreferences()
  return (
    <div
      ref={box}
      className={cx('relative overflow-hidden bg-sunken', fills ? 'min-h-48 flex-1' : 'h-64 sm:h-[min(60dvh,40rem)]')}
      onClick={isInspecting ? undefined : controller.toggle}
    >
      <div
        ref={screen}
        // rrweb turns the pointer off in its frame. The tools of the browser need it to pick an element.
        className={cx('absolute top-1/2 left-1/2 origin-center bg-surface', isInspecting && '[&_iframe]:pointer-events-auto!')}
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
      ) : isEnded && next && autoplay !== null ? (
        <UpNext next={next} />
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
      {!error && !isWaiting && !isBlank && !isPlaying && !isInspecting && !(isEnded && next && autoplay !== null) && (
        <div aria-hidden className="absolute inset-0 flex items-center justify-center">
          <span className="rounded-full bg-solid p-4 text-on-solid shadow-popup">
            {isEnded ? <RotateCcw size={24} /> : <Play size={24} />}
          </span>
        </div>
      )}
    </div>
  )
}

/** At the end, the next recording starts after a moment, unless somebody is still there and moves the mouse. */
function UpNext({ next }: { next: Next }) {
  const [left, setLeft] = useState<number | null>(PAUSE)
  const run = useRef(next.run)
  useEffect(() => {
    run.current = next.run
  })
  useEffect(() => {
    if (left === null) return
    if (left <= 0) return void run.current()
    const timer = setTimeout(() => setLeft(left - 1), 1000)
    return () => clearTimeout(timer)
  }, [left])
  useEffect(() => {
    const stop = () => setLeft(null)
    window.addEventListener('pointermove', stop, { once: true })
    return () => window.removeEventListener('pointermove', stop)
  }, [])
  return (
    <Cover>
      <div className="flex flex-col items-center gap-2" onClick={(event) => event.stopPropagation()}>
        <p role="status">{left === null ? 'This recording is over.' : `The next recording starts in ${left} s`}</p>
        {next.label && <p className="text-muted">{next.label}</p>}
        <Button icon={<StepForward size={14} aria-hidden />} onClick={next.run}>
          Play next
        </Button>
      </div>
    </Cover>
  )
}

function Cover({ children }: { children: ReactNode }) {
  return (
    <div className="absolute inset-0 flex items-center justify-center p-4 text-center">
      <div className="rounded-md bg-raised px-4 py-3 shadow-popup">{children}</div>
    </div>
  )
}
