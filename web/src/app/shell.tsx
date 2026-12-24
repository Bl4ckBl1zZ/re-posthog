import { Dialog } from '@base-ui/react/dialog'
import { Outlet, useRouterState } from '@tanstack/react-router'
import { Menu as MenuIcon, Search, X } from 'lucide-react'
import { Suspense, useEffect, useRef, useState } from 'react'

import { IconButton } from '@/components/button'
import { ConfirmEmailNotice, useMustConfirmEmail } from '@/features/auth/confirm-email'
import { ProjectColors } from '@/features/insights/themes'
import { MemberNoticeBar } from '@/features/settings/member-notice'
import { cx } from '@/lib/cx'

import { AccountMenu } from './account-menu'
import { isCollapsed, onReveal, sidebarTab, sidebarWidth } from './files-state'
import { FrameDialogs } from './frame-dialogs'
import { openInFrame } from './open'
import { ResizeHandle } from './resize-handle'
import { InFrame } from './root'
import { ScenePanelSlot } from './scene-panel'
import { useCurrentProject, useTeamId } from './session'
import { FrameKeys } from './shortcuts'
import { Rail, Sidebar, useAutoStar } from './sidebar'

const NARROWEST = 180
const WIDEST = 480
/** The first steps of a new project take the whole screen. */
const FULL_SCREEN = /^\/project\/\d+\/onboarding\/?$/

/** Sidebar, content and panel of every page in a project. */
export function Shell() {
  const teamId = useTeamId()
  const { member_notice: notice } = useCurrentProject().organization
  const mustConfirm = useMustConfirmEmail()
  const [drawer, setDrawer] = useState(false)
  const path = useRouterState({ select: (state) => state.location.pathname })
  const isFull = FULL_SCREEN.test(path)
  useAutoStar()

  // Going to another page closes the drawer, and so does anything that opens over it.
  const [lastPath, setLastPath] = useState(path)
  if (path !== lastPath) {
    setLastPath(path)
    setDrawer(false)
  }

  useEffect(() => {
    // Ready before it is needed: when a session has ended, the server may have a new release.
    void import('./sign-in-again').catch(() => undefined)
  }, [])
  useEffect(
    () =>
      onReveal(() => {
        if (window.matchMedia('(max-width: 767px)').matches) setDrawer(true)
      }),
    [],
  )

  return (
    <div className={cx('flex min-h-dvh flex-col', !isFull && 'md:flex-row')}>
      <a
        href="#content"
        className="sr-only z-50 rounded-md bg-solid px-3 py-2 text-on-solid focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Skip to content
      </a>

      {!isFull && <SideColumn />}
      {isFull && (
        // The way to another project, and to sign out.
        <header className="flex h-14 items-center px-4">
          <div className="w-60 max-w-full">
            <AccountMenu />
          </div>
        </header>
      )}

      {!isFull && (
        <header className="sticky top-0 z-20 flex h-12 items-center gap-2 border-b border-line bg-page px-2 md:hidden">
          <Dialog.Root open={drawer} onOpenChange={setDrawer}>
            <Dialog.Trigger render={<IconButton label="Open navigation" icon={<MenuIcon size={18} aria-hidden />} />} />
            <Dialog.Portal>
              <Dialog.Backdrop className="fixed inset-0 z-30 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0" />
              <Dialog.Popup className="fixed inset-y-0 left-0 z-30 flex w-72 max-w-[85vw] bg-page shadow-popup transition-transform outline-none data-ending-style:-translate-x-full data-starting-style:-translate-x-full">
                <Dialog.Title className="sr-only">Navigation</Dialog.Title>
                <Sidebar hasClose />
                <div className="absolute top-3 right-2">
                  <Dialog.Close render={<IconButton label="Close navigation" icon={<X size={16} aria-hidden />} />} />
                </div>
              </Dialog.Popup>
            </Dialog.Portal>
          </Dialog.Root>
          <div className="min-w-0 flex-1">
            <AccountMenu />
          </div>
          <IconButton label="Search" icon={<Search size={16} aria-hidden />} onClick={() => openInFrame('palette')} />
        </header>
      )}

      <main id="content" tabIndex={-1} className="min-w-0 flex-1 px-4 py-4 outline-none md:px-6 md:py-5">
        {mustConfirm && (
          <div className="mb-4">
            <ConfirmEmailNotice />
          </div>
        )}
        {/* What an organisation says to all is not in the way of the first steps. */}
        {notice && !isFull && (
          <div className="mb-4">
            <MemberNoticeBar notice={notice} />
          </div>
        )}
        <Suspense>
          {/* Nothing of a page is kept for another project: not what was typed, not what is open. */}
          <InFrame key={teamId} value>
            <ProjectColors teamId={teamId}>
              <Outlet />
            </ProjectColors>
          </InFrame>
        </Suspense>
      </main>
      {!isFull && <ScenePanelSlot />}

      <FrameKeys />
      <FrameDialogs />
    </div>
  )
}

/** The sidebar at the left of larger screens: as wide as somebody has made it, or closed to pictures. */
function SideColumn() {
  const collapsed = isCollapsed.use()
  const width = sidebarWidth.use()
  const [isOver, setOver] = useState(false)
  const column = useRef<HTMLElement>(null)
  const path = useRouterState({ select: (state) => state.location.pathname })

  // Open over the page for once: any other page, a click beside it or Escape close it again.
  const [lastPath, setLastPath] = useState(path)
  if (path !== lastPath) {
    setLastPath(path)
    setOver(false)
  }
  useEffect(() => onReveal(() => setOver(true)), [])
  const isFloating = collapsed && isOver
  useEffect(() => {
    if (!isFloating) return
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target instanceof Element ? event.target : null
      // Its menus and dialogs lie outside of it.
      if (!target || column.current?.contains(target) || target.closest('[role=menu], [role=dialog], [role=alertdialog], [data-base-ui-portal]')) return
      setOver(false)
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) setOver(false)
    }
    document.addEventListener('pointerdown', onPointerDown)
    document.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown)
      document.removeEventListener('keydown', onKeyDown)
    }
  }, [isFloating])

  const handle = (
    <ResizeHandle
      label="Width of the sidebar"
      side="right"
      width={width}
      min={NARROWEST}
      max={WIDEST}
      onResize={sidebarWidth.set}
      onClose={() => isCollapsed.set(true)}
    />
  )
  if (!collapsed) {
    return (
      <aside ref={column} aria-label="Sidebar" style={{ width }} className="sticky top-0 z-20 hidden h-dvh shrink-0 border-r border-line bg-page md:flex">
        <Sidebar />
        {handle}
      </aside>
    )
  }
  return (
    <aside ref={column} aria-label="Sidebar" className="sticky top-0 z-20 hidden h-dvh w-11.25 shrink-0 border-r border-line bg-page md:flex">
      <Rail
        onOpen={(tab) => {
          if (tab) sidebarTab.set(tab)
          setOver(true)
        }}
      />
      {isFloating && (
        <div style={{ width }} className="absolute inset-y-0 left-0 flex border-r border-line bg-page shadow-popup">
          <Sidebar />
        </div>
      )}
      <button
        type="button"
        aria-label="Open the sidebar"
        title="Open the sidebar"
        onClick={() => isCollapsed.set(false)}
        className="absolute inset-y-0 -right-0.75 w-1.5 cursor-col-resize hover:bg-accent focus-visible:bg-accent"
      />
    </aside>
  )
}
