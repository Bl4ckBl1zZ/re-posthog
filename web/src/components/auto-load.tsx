import { useEffect, useRef } from 'react'

import type { MoreRows } from '@/api/pages'

/**
 * Stands at the end of a list and asks for the next page while it is in sight. After a failure it waits, as the button of the
 * list does. `count` is the number of rows so far.
 */
export function AutoLoad({ more, count }: { more: MoreRows; count: number }) {
  const element = useRef<HTMLDivElement>(null)
  const { load } = more
  const latest = useRef(load)
  useEffect(() => {
    latest.current = load
  })
  const isReady = more.hasMore && !more.isLoading && more.error === null
  useEffect(() => {
    if (!isReady || !element.current || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver((entries) => {
      if (entries.some(({ isIntersecting }) => isIntersecting)) latest.current()
    })
    observer.observe(element.current)
    return () => observer.disconnect()
    // Watches anew after every page: a short one can leave the end in sight.
  }, [isReady, count])
  return <div ref={element} aria-hidden className="h-px shrink-0" />
}
