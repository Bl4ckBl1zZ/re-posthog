import { act } from '@testing-library/react'
import { vi } from 'vitest'

/** Elements have no place in these tests. This lets a test say that the end of a list has come into sight. */
export function watchSight() {
  const watched = new Map<Element, IntersectionObserverCallback>()
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      private readonly own = new Set<Element>()
      private readonly tell: IntersectionObserverCallback
      constructor(tell: IntersectionObserverCallback) {
        this.tell = tell
      }
      observe(element: Element) {
        this.own.add(element)
        watched.set(element, this.tell)
      }
      disconnect() {
        for (const element of this.own) watched.delete(element)
      }
    },
  )
  return {
    /** Everything that is watched now comes into sight. */
    reach: () =>
      act(() => {
        for (const [target, tell] of [...watched]) tell([{ target, isIntersecting: true } as unknown as IntersectionObserverEntry], undefined as unknown as IntersectionObserver)
      }),
  }
}
