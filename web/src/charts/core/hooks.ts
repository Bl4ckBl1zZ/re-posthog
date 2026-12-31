import { useCallback, useEffect, useLayoutEffect, useState, type RefObject } from 'react'

/** True from the moment the element comes near the screen. Stays true. */
export function useSeen(ref: RefObject<HTMLElement | null>): boolean {
  const [seen, setSeen] = useState(false)
  useEffect(() => {
    const element = ref.current
    if (seen || !element) return
    const show = () => setSeen(true)
    const observer = new IntersectionObserver((entries) => entries.some((entry) => entry.isIntersecting) && show(), {
      rootMargin: '200px',
    })
    observer.observe(element)
    window.addEventListener('beforeprint', show)
    return () => {
      observer.disconnect()
      window.removeEventListener('beforeprint', show)
    }
  }, [ref, seen])
  return seen
}

/**
 * The whole pixels that fit into an element. `clientWidth` rounds, also up: with a display scale of 150 %, 542.67
 * becomes 543. A drawing of that width gets scrollbars, is drawn narrower because of them, loses them, and so on forever.
 */
export function fittingWidth(element: HTMLElement): number {
  // Not `getBoundingClientRect`, which is smaller while a dialog grows into its place.
  const exact = parseFloat(getComputedStyle(element).width)
  return element.offsetWidth > exact ? Math.max(0, element.clientWidth - 1) : element.clientWidth
}

/** Of an element whose padding and border are part of its width, as with all of ours. */
export function useWidth(ref: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const update = () => setWidth(fittingWidth(element))
    update()
    const observer = new ResizeObserver(update)
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref])
  return width
}

export interface Hidden {
  has: (key: string) => boolean
  toggle: (key: string) => void
  /** Hide all others, or show all when it already is the only one. */
  only: (key: string) => void
  /** Replace all hidden keys. */
  set: (keys: string[]) => void
}

export function useHidden(
  keys: readonly string[],
  controlled: readonly string[] | undefined,
  onChange: ((hidden: string[]) => void) | undefined,
): Hidden {
  const [own, setOwn] = useState<readonly string[]>([])
  const hidden = controlled ?? own
  const set = (next: string[]) => {
    setOwn(next)
    onChange?.(next)
  }
  const has = useCallback((key: string) => hidden.includes(key), [hidden])
  return {
    has,
    set,
    toggle: (key) => set(hidden.includes(key) ? hidden.filter((other) => other !== key) : [...hidden, key]),
    only: (key) => {
      const others = keys.filter((other) => other !== key)
      set(!has(key) && others.every(has) ? [] : others)
    },
  }
}

type Job = () => void
const queue = new Set<Job>()
let frame = 0

function run() {
  frame = 0
  const end = performance.now() + 8
  for (const job of queue) {
    queue.delete(job)
    job()
    if (performance.now() > end) break
  }
  if (queue.size) frame = requestAnimationFrame(run)
}

/** Draws in the next frame. Many charts are spread over frames, so scrolling stays smooth. */
export function schedule(job: Job): () => void {
  queue.add(job)
  if (!frame) frame = requestAnimationFrame(run)
  return () => queue.delete(job)
}
