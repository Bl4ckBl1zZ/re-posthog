import { type Item, type RawEvent, TYPE } from './events'
import { type Segment, segmentAt, toSegments } from './segments'
import { type Chunk, findSnapshot, RecordingStore } from './store'

/** What is used of rrweb, so that tests can do without a browser. Times are after the first event. */
export interface Screen {
  play: (offset: number) => void
  pause: (offset?: number) => void
  setSpeed: (speed: number) => void
  setMuted?: (muted: boolean) => void
  add: (event: RawEvent) => void
  time: () => number
  destroy: () => void
}

export interface Size {
  width: number
  height: number
}

interface Options {
  chunks: readonly Chunk[]
  /** Milliseconds. */
  start: number
  end: number
  /** Null for no limit. */
  load: (range: { start: number | null; end: number | null }, signal: AbortSignal) => Promise<{ items: Item[]; damaged: number }>
  /** How it starts. */
  speed?: number
  skips?: boolean
  isMuted?: boolean
  /** At least two events, the first of them a picture of the whole page. */
  createScreen: (events: RawEvent[], onSize: (size: Size) => void) => Screen
}

export interface PlayerState {
  /** Milliseconds, as in the events. */
  time: number
  isPlaying: boolean
  /** It waits for data. */
  isWaiting: boolean
  isEnded: boolean
  speed: number
  skips: boolean
  isMuted: boolean
  /** The window that is always shown. Null: the one that is used. */
  followed: string | null
  /** The window that is shown now. */
  windowId: string | null
  /** Size of the recorded window. */
  size: Size | null
  segments: readonly Segment[]
  /** Everything that was loaded, in order. */
  items: readonly Item[]
  loaded: readonly { start: number; end: number }[]
  isComplete: boolean
  /** Events that could not be read. */
  damaged: number
  /** There is nothing to show at this time. */
  isBlank: boolean
  error: Error | null
}

interface Shown {
  screen: Screen
  windowId: string
  /** Time of its first and last event. */
  base: number
  until: number
}

/** Chunks to load ahead of what is played. */
const AHEAD = 6
/** Up to this size, everything is loaded, so that the lists next to the player are complete. */
const LOAD_ALL = 24 * 1024 * 1024
const MAX_DRIFT = 400
const NOTIFY_EVERY = 100
const HOLD = 5000
/** How long somebody can look at what the last action has done, before a pause is left out. */
const LINGER = 1500

/**
 * Plays one recording. It has its own clock, and tells rrweb, which plays one window from one
 * full picture on, where to be: windows change, data is missing and pauses are left out.
 */
export class PlayerController {
  readonly #store: RecordingStore
  readonly #listeners = new Set<() => void>()
  #state: PlayerState
  /** The segments of the loaded part around the current time, and its events. */
  #run: { from: number; to: number; items: Item[]; until: number } | null = null
  #screen: Shown | null = null
  #loading: { index: number; stop: AbortController } | null = null
  #notified = 0
  /** Someone went here on purpose, so nothing is skipped before this time. */
  #hold = 0
  #isClosed = false

  constructor(private readonly options: Options) {
    this.#store = new RecordingStore(options.chunks)
    this.#state = {
      time: options.start,
      isPlaying: false,
      isWaiting: true,
      isEnded: false,
      speed: options.speed ?? 1,
      skips: options.skips ?? true,
      isMuted: options.isMuted ?? false,
      followed: null,
      windowId: null,
      size: null,
      segments: [],
      items: [],
      loaded: [],
      isComplete: false,
      damaged: 0,
      isBlank: false,
      error: null,
    }
  }

  get start() {
    return this.options.start
  }
  get end() {
    return this.options.end
  }

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener)
    return () => this.#listeners.delete(listener)
  }
  getState = () => this.#state

  #set(next: Partial<PlayerState>) {
    this.#state = { ...this.#state, ...next }
    for (const listener of this.#listeners) listener()
  }

  /** Starts to load. */
  open(time = this.options.start) {
    this.#isClosed = false
    this.seek(time)
  }

  close() {
    this.#isClosed = true
    this.#loading?.stop.abort()
    this.#loading = null
    this.#screen?.screen.destroy()
    this.#screen = null
  }

  play() {
    if (this.#state.isEnded) this.seek(this.options.start)
    this.#set({ isPlaying: true })
    this.#show()
  }

  pause() {
    this.#set({ isPlaying: false })
    this.#screen?.screen.pause()
  }

  toggle = () => (this.#state.isPlaying ? this.pause() : this.play())

  setSpeed(speed: number) {
    this.#set({ speed })
    this.#screen?.screen.setSpeed(speed)
  }

  setSkips(skips: boolean) {
    this.#set({ skips })
  }

  setMuted(isMuted: boolean) {
    this.#set({ isMuted })
    this.#screen?.screen.setMuted?.(isMuted)
  }

  /** Shows only one window, or with null again the one that is used. */
  follow(followed: string | null) {
    this.#set({ followed })
    this.#run = null
    this.#screen?.screen.destroy()
    this.#screen = null
    this.#updateRun()
    this.#show(true)
    void this.#pump()
  }

  seek(time: number) {
    const { start, end } = this.options
    const next = Math.min(Math.max(time, start), end)
    this.#set({ time: next, isEnded: false, isBlank: false })
    this.#hold = next > start ? next + HOLD : 0
    this.#updateRun()
    this.#show(true)
    void this.#pump()
  }

  /** Makes the picture again, after something changed in how it is made. */
  redraw() {
    this.#screen?.screen.destroy()
    this.#screen = null
    this.#show(true)
  }

  retry() {
    this.#set({ error: null })
    void this.#pump()
  }

  /** Moves on by `elapsed` milliseconds of the viewer. */
  tick(elapsed: number) {
    const { isPlaying, isWaiting, speed, skips, segments } = this.#state
    if (!isPlaying || isWaiting) return
    // After the browser has slept, it goes on where it was.
    let time = this.#state.time + Math.min(elapsed, 1000) * speed
    const segment = segmentAt(segments, time)
    const isJump = skips && time >= this.#hold && segment?.isActive === false && time >= segment.start + LINGER * speed && segment.end - time > 1000
    if (isJump) time = segment.end - 500
    const run = this.#run
    if (!run || time >= run.until) {
      const shown = this.#screen
      if (run && run.to === this.#store.chunks.length - 1) {
        // Its clock is a little behind, and it leaves out what happens at the very time.
        if (shown) shown.screen.pause(this.options.end - shown.base + 1)
        this.#set({ time: this.options.end, isPlaying: false, isEnded: true })
        return
      }
      shown?.screen.pause()
      const until = run?.until ?? time
      this.#set({ time: until })
      this.#updateRun()
      this.#show()
      void this.#pump()
      return
    }
    this.#state = { ...this.#state, time }
    const window = this.#windowAt(time)
    const screen = this.#screen
    if (!screen || screen.windowId !== window) this.#show()
    else {
      const offset = time - screen.base
      // After its last event, rrweb stops and has no time any more.
      const isBehind = Math.abs(screen.screen.time() - offset) > MAX_DRIFT * Math.max(1, speed)
      if (isJump || (isBehind && time < screen.until)) screen.screen.play(offset)
    }
    const now = performance.now()
    if (isJump || now - this.#notified >= NOTIFY_EVERY) {
      this.#notified = now
      this.#set({})
      void this.#pump()
    }
  }

  #windowAt(time: number): string | undefined {
    const { segments, followed } = this.#state
    if (followed !== null) return followed
    return (segmentAt(segments, time) ?? segments[0])?.windowId
  }

  /** After something was loaded, or the time has jumped. */
  #updateRun() {
    const { time, segments, followed } = this.#state
    const index = this.#store.chunkAt(time)
    const run = this.#store.runAt(index)
    if (!run) {
      this.#run = null
      this.#set({ isWaiting: true })
      return
    }
    if (this.#run?.from === run.from && this.#run.to === run.to && segments.length > 0) return
    const items = this.#store.items(run)
    const until = this.#store.chunks[run.to]?.end ?? this.options.end + 1
    const from = run.from === 0 ? this.options.start : (this.#store.chunks[run.from]?.start ?? this.options.start)
    this.#run = { ...run, items, until }
    // What others do does not count, if only one window is shown.
    const used = followed === null ? items : items.filter(({ windowId }) => windowId === followed)
    this.#set({ segments: toSegments(used, from, until) })
  }

  #windowItems(windowId: string): Item[] {
    return this.#run?.items.filter((item) => item.windowId === windowId) ?? []
  }

  /** Whether what came before is needed to show the current time. */
  #needsBefore(): boolean {
    const run = this.#run
    const window = this.#windowAt(this.#state.time)
    if (!run || run.from === 0) return false
    const { time } = this.#state
    const isFull = ({ windowId, event }: Item) => windowId === window && event.type === TYPE.Full && event.timestamp <= time
    return !run.items.some(isFull)
  }

  /** Makes the picture fit the time. */
  #show(isSeek = false) {
    const { time, isPlaying, speed } = this.#state
    const windowId = this.#windowAt(time)
    if (this.#isClosed || !this.#run || time > this.#run.until || this.#needsBefore() || windowId === undefined) {
      this.#screen?.screen.pause()
      // An empty part, such as one whose file is lost, is no reason to wait.
      const isEmpty = this.#run !== null && this.#run.items.length === 0 && this.#run.from === 0
      this.#set({ isWaiting: !isEmpty || !this.#store.isComplete, isBlank: isEmpty && this.#store.isComplete })
      return
    }
    let shown = this.#screen
    const fits = shown?.windowId === windowId && shown.base <= time
    if (!shown || !fits) {
      const items = this.#windowItems(windowId)
      const first = findSnapshot(items, time)
      const events = first < 0 ? [] : items.slice(first).map(({ event }) => event)
      const [start] = events
      if (!start) {
        // Nothing to draw. It can come with the next chunk.
        this.#set({ isWaiting: !this.#store.isComplete, isBlank: this.#store.isComplete })
        return
      }
      // Without a size, rrweb shows nothing.
      if (start.type !== TYPE.Meta) {
        const meta = items.slice(0, first).findLast(({ event }) => event.type === TYPE.Meta)?.event.data
        events.unshift({ type: TYPE.Meta, timestamp: start.timestamp, data: meta ?? { href: '', width: 1280, height: 720 } })
      }
      // rrweb needs two.
      if (events.length < 2) events.push({ type: TYPE.Custom, timestamp: start.timestamp + 1, data: { tag: 'end', payload: null } })
      shown?.screen.destroy()
      this.#screen = null
      const screen = this.options.createScreen(events, (size) => this.#set({ size }))
      screen.setSpeed(speed)
      screen.setMuted?.(this.#state.isMuted)
      this.#set({ windowId })
      shown = { screen, windowId, base: start.timestamp, until: events.at(-1)?.timestamp ?? start.timestamp }
      this.#screen = shown
    }
    this.#set({ isWaiting: false, isBlank: false })
    const { screen, base } = shown
    // At the end, rrweb must go past the last event to show it.
    const offset = Math.max(0, time - base) + (time >= this.options.end ? 1 : 0)
    if (isPlaying) screen.play(offset)
    else if (isSeek || !fits) screen.pause(offset)
  }

  #next(): number | null {
    const { time } = this.#state
    const { chunks, isLoaded } = this.#store
    const current = this.#store.chunkAt(time)
    if (!isLoaded(current)) return current
    const run = this.#store.runAt(current)
    if (run && this.#needsBefore()) return run.from - 1
    const total = chunks.reduce((sum, { size }) => sum + size, 0)
    const last = total <= LOAD_ALL ? chunks.length - 1 : Math.min(chunks.length - 1, current + AHEAD)
    for (let index = current; index <= last; index++) if (!isLoaded(index)) return index
    if (total > LOAD_ALL) return null
    const missing = chunks.findIndex((_, index) => !isLoaded(index))
    return missing < 0 ? null : missing
  }

  async #pump(): Promise<void> {
    if (this.#isClosed || this.#state.error) return
    const index = this.#next()
    if (index === null) return
    if (this.#loading) {
      // Only something that is not needed now is in the way.
      if (this.#loading.index === index || !this.#state.isWaiting) return
      this.#loading.stop.abort()
    }
    const loading = { index, stop: new AbortController() }
    this.#loading = loading
    const { chunks } = this.#store
    const range = {
      start: index === 0 ? null : (chunks[index]?.start ?? null),
      end: chunks[index]?.end ?? null,
    }
    try {
      const { items, damaged } = await this.options.load(range, loading.stop.signal)
      if (this.#loading !== loading) return
      this.#loading = null
      this.#store.add(index, items)
      this.#onLoaded(index, items, damaged)
    } catch (error) {
      if (this.#loading !== loading) return
      this.#loading = null
      this.#set({ error: error instanceof Error ? error : new Error('The recording could not be loaded.') })
      return
    }
    void this.#pump()
  }

  #onLoaded(index: number, items: Item[], damaged: number) {
    this.#set({
      items: this.#store.all(),
      loaded: this.#store.loadedParts(this.options.end),
      isComplete: this.#store.isComplete,
      damaged: this.#state.damaged + damaged,
    })
    const before = this.#run
    this.#updateRun()
    const screen = this.#screen
    // What follows goes into the picture that is there. What came before it is of no use for it.
    if (screen && before && this.#run && this.#run.from === before.from && index > before.to) {
      const added = items.filter(({ windowId }) => windowId === screen.windowId).map(({ event }) => event)
      added.sort((a, b) => a.timestamp - b.timestamp)
      for (const event of added) screen.screen.add(event)
      screen.until = Math.max(screen.until, added.at(-1)?.timestamp ?? 0)
    } else if (screen && index > (before?.to ?? -1) && this.#run && index <= this.#run.to) {
      // Two loaded parts met. Made again when it is shown the next time.
      screen.screen.destroy()
      this.#screen = null
    }
    if (this.#state.isWaiting || !this.#screen) this.#show(true)
  }
}
