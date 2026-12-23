import { Dialog } from '@base-ui/react/dialog'
import { Link, Outlet, useRouterState } from '@tanstack/react-router'
import { Menu as MenuIcon, Search, X } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { isDialogOpen } from '@/components/dialog'
import { Kbd } from '@/components/page'
import { Tooltip } from '@/components/tooltip'
import { ConfirmEmailNotice, useMustConfirmEmail } from '@/features/auth/confirm-email'
import { ProjectColors } from '@/features/insights/themes'

import { AccountMenu } from './account-menu'
import { type FeatureNav, NAV_FOOTER, NAV_GROUPS, NAV_TOP } from './nav'
import { InFrame } from './root'
import { useMe, useTeamId } from './session'
import { ProjectSwitcher } from './switcher'

const CommandPalette = lazy(() => import('./command-palette'))
const isMac = /Mac|iPhone|iPad/.test(navigator.userAgent)

/** Sidebar and content of every page in a project. */
export function Shell() {
  const teamId = useTeamId()
  const mustConfirm = useMustConfirmEmail()
  const [palette, setPalette] = useState(false)
  const [drawer, setDrawer] = useState(false)
  const path = useRouterState({ select: (state) => state.location.pathname })

  // Going to another page closes the drawer.
  const [lastPath, setLastPath] = useState(path)
  if (path !== lastPath) {
    setLastPath(path)
    setDrawer(false)
  }

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key.toLowerCase() !== 'k' || !(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return
      event.preventDefault()
      // It would leave the page, and what the dialog shows may never be shown again.
      if (isDialogOpen()) return
      setPalette((open) => !open)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [])

  useEffect(() => {
    // Ready before it is needed: when a session has ended, the server may have a new release.
    void import('./sign-in-again').catch(() => undefined)
  }, [])

  const openPalette = () => {
    setDrawer(false)
    setPalette(true)
  }

  return (
    <div className="flex min-h-dvh flex-col md:flex-row">
      <a
        href="#content"
        className="sr-only z-50 rounded-md bg-solid px-3 py-2 text-on-solid focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Skip to content
      </a>

      <aside className="sticky top-0 hidden h-dvh w-56 shrink-0 border-r border-line md:flex">
        <Sidebar onSearch={openPalette} />
      </aside>

      <header className="sticky top-0 z-20 flex h-12 items-center gap-2 border-b border-line bg-page px-2 md:hidden">
        <Dialog.Root open={drawer} onOpenChange={setDrawer}>
          <Dialog.Trigger render={<IconButton label="Open navigation" icon={<MenuIcon size={18} aria-hidden />} />} />
          <Dialog.Portal>
            <Dialog.Backdrop className="fixed inset-0 z-30 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0" />
            <Dialog.Popup className="fixed inset-y-0 left-0 z-30 flex w-72 max-w-[85vw] bg-page shadow-popup transition-transform outline-none data-ending-style:-translate-x-full data-starting-style:-translate-x-full">
              <Dialog.Title className="sr-only">Navigation</Dialog.Title>
              <Sidebar onSearch={openPalette} />
              <div className="absolute top-3 right-2">
                <Dialog.Close render={<IconButton label="Close navigation" icon={<X size={16} aria-hidden />} />} />
              </div>
            </Dialog.Popup>
          </Dialog.Portal>
        </Dialog.Root>
        <div className="min-w-0 flex-1">
          <ProjectSwitcher />
        </div>
        <IconButton label="Search" icon={<Search size={16} aria-hidden />} onClick={openPalette} />
      </header>

      <main id="content" tabIndex={-1} className="min-w-0 flex-1 px-4 py-4 outline-none md:px-6 md:py-5">
        {mustConfirm && (
          <div className="mb-4">
            <ConfirmEmailNotice />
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

      {palette && (
        <Suspense>
          <CommandPalette onClose={() => setPalette(false)} />
        </Suspense>
      )}
    </div>
  )
}

function Sidebar({ onSearch }: { onSearch: () => void }) {
  const entries = useRef<HTMLDivElement>(null)
  useEffect(() => {
    entries.current?.querySelector('[aria-current=page]')?.scrollIntoView({ block: 'nearest' })
  }, [])
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3 p-2">
      <div className="flex flex-col gap-2 pr-9 md:pr-0">
        <ProjectSwitcher />
      </div>
      <Tooltip content={isMac ? 'Cmd K' : 'Ctrl K'} side="right">
        <Button onClick={onSearch} icon={<Search size={14} className="text-muted" aria-hidden />}>
          <span className="flex-1 text-left font-normal text-muted">Search</span>
          <span aria-hidden className="hidden md:inline">
            <Kbd>{isMac ? '⌘K' : 'Ctrl K'}</Kbd>
          </span>
        </Button>
      </Tooltip>
      <nav aria-label="Main" className="flex min-h-0 flex-1 flex-col gap-2">
        {/* Settings and the account stay in sight on low screens. What fades out says that there is more below. */}
        <div ref={entries} className="-mx-2 flex min-h-0 flex-1 scroll-pb-6 flex-col gap-4 overflow-y-auto mask-b-from-[calc(100%-1.5rem)] px-2 pt-0.5 pb-6">
          {NAV_TOP.length > 0 && <NavList features={NAV_TOP} />}
          {NAV_GROUPS.map((group) => (
            <div key={group.label}>
              <h2 className="px-2 pb-1 text-xs text-muted">{group.label}</h2>
              <NavList features={group.features} />
            </div>
          ))}
        </div>
        <NavList features={NAV_FOOTER} />
      </nav>
      <div className="border-t border-line pt-2">
        <AccountMenu />
      </div>
    </div>
  )
}

function NavList({ features }: { features: FeatureNav[] }) {
  const teamId = useTeamId()
  const path = useRouterState({ select: (state) => state.location.pathname })
  const { is_staff: isInstanceAdmin = false } = useMe()
  return (
    <ul className="flex flex-col gap-px">
      {features
        .flatMap((feature) => feature.items)
        .filter((item) => !item.instanceAdmin || isInstanceAdmin)
        .map(({ label, to, icon: Icon, covers = [] }) => (
          <li key={to}>
            <Link
              to={to}
              params={{ teamId }}
              // On its own page the link says so by itself.
              aria-current={covers.some((begin) => path.startsWith(`/project/${teamId}/${begin}`)) ? 'page' : undefined}
              className="flex h-7.5 items-center gap-2 rounded-md px-2 text-muted hover:bg-sunken hover:text-text aria-[current=page]:bg-accent-soft aria-[current=page]:font-medium aria-[current=page]:text-accent pointer-coarse:h-10"
            >
              <Icon size={15} aria-hidden />
              {label}
            </Link>
          </li>
        ))}
    </ul>
  )
}
