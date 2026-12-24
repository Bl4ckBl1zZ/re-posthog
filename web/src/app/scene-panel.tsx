import { useRouterState } from '@tanstack/react-router'
import { X } from 'lucide-react'
import { useCallback, useEffect, useSyncExternalStore } from 'react'

import { IconButton } from '@/components/button'

import { local } from './local'
import { ResizeHandle } from './resize-handle'

/**
 * The place at the right of a page for what belongs to it: actions, folder, tags, comments, history.
 *
 * A page fills it with `ScenePanel` of `components/scene.tsx`, which draws its children into the element
 * of `useScenePanelHost` with a portal. While the panel is closed there is no such element, so nothing
 * of it loads. A page without a `ScenePanel` leaves it empty, and an empty one is not shown.
 */

const isOpen = local<boolean>('panel.open', false)
const width = local<number>('panel.width', 330)
const MIN = 280
const MAX = 800

/** `open` is remembered by the browser. The button at the title of a page and the key `]` use `toggle`. */
export function useScenePanel(): { open: boolean; toggle(): void } {
  const open = isOpen.use()
  const toggle = useCallback(() => isOpen.set(!isOpen.get()), [])
  return { open, toggle }
}

/** For links and actions that need the panel, such as "Comment". */
export const openScenePanel = () => isOpen.set(true)

let host: HTMLElement | null = null
const listeners = new Set<() => void>()
const setHost = (element: HTMLElement | null) => {
  host = element
  for (const listener of listeners) listener()
}
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

/** Where `ScenePanel` draws. Null while the panel is closed. */
export const useScenePanelHost = (): HTMLElement | null => useSyncExternalStore(subscribe, () => host)

/** Stands once in the shell, next to the page. */
export function ScenePanelSlot() {
  const { open } = useScenePanel()
  const size = width.use()
  const hash = useRouterState({ select: (state) => state.location.hash })

  // A link can point to the panel: `#panel`, or `#panel=discussion` as in PostHog.
  useEffect(() => {
    if (/^panel(=|$)/.test(hash)) openScenePanel()
  }, [hash])

  if (!open) return null
  const close = () => isOpen.set(false)
  return (
    // An empty one takes no room, also not its shadow on small screens.
    <div className="contents has-[#scene-panel:empty]:hidden">
      {/* On small screens it lies over the page, and a click next to it closes it. */}
      <div aria-hidden onClick={close} className="fixed inset-0 z-20 bg-black/40 lg:hidden" />
      <aside
        aria-label="About this page"
        style={{ width: size }}
        className="fixed inset-y-0 right-0 z-20 flex max-w-[92vw] shrink-0 flex-col border-l border-line bg-page lg:sticky lg:top-0 lg:z-auto lg:h-dvh"
      >
        <ResizeHandle label="Width of the panel" side="left" width={size} min={MIN} max={MAX} onResize={width.set} onClose={close} />
        <div className="flex h-10 shrink-0 items-center justify-between gap-2 border-b border-line pr-1 pl-3">
          <h2 className="text-xs font-semibold text-muted">About this page</h2>
          {/* On large screens the button at the title of the page closes it. Here it lies below the panel. */}
          <span className="lg:hidden">
            <IconButton label="Close panel" size="sm" icon={<X size={14} aria-hidden />} onClick={close} />
          </span>
        </div>
        <div id="scene-panel" ref={setHost} className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3" />
      </aside>
    </div>
  )
}
