import { Link, Outlet, useRouterState } from '@tanstack/react-router'
import { useEffect, useRef } from 'react'

import { useTeamId } from '@/app/session'

import { SECTIONS } from './sections'

const GROUPS = [...new Set(SECTIONS.map(({ group }) => group))].map(
  (group) => [group, SECTIONS.filter((section) => section.group === group)] as const,
)

/** A menu of links next to the open section. On small screens it is a row that scrolls. */
export function SettingsLayout() {
  const teamId = useTeamId()
  const path = useRouterState({ select: (state) => state.location.pathname })
  const menu = useRef<HTMLElement>(null)
  // On small screens the open section can be out of sight in the row.
  useEffect(() => {
    const current = menu.current?.querySelector<HTMLElement>('[aria-current=page]')
    if (!menu.current || !current) return
    menu.current.scrollLeft = current.offsetLeft - (menu.current.clientWidth - current.offsetWidth) / 2
  }, [path])
  return (
    <div className="flex max-w-6xl flex-col gap-5 lg:flex-row lg:gap-8">
      <nav
        ref={menu}
        aria-label="Settings"
        className="relative -mx-4 overflow-x-auto px-4 lg:mx-0 lg:w-48 lg:shrink-0 lg:overflow-visible lg:px-0"
      >
        <ul className="flex gap-1 border-b border-line lg:sticky lg:top-5 lg:flex-col lg:gap-5 lg:border-0">
          {GROUPS.map(([group, sections]) => (
            <li key={group}>
              <h2 className="hidden px-2 pb-1 text-xs text-muted lg:block">{group}</h2>
              <ul className="flex gap-1 lg:flex-col lg:gap-px">
                {sections.map(({ label, to }) => (
                  <li key={to}>
                    <Link
                      to={to}
                      params={{ teamId }}
                      className="flex h-9 items-center border-b-2 border-transparent px-2 whitespace-nowrap text-muted outline-offset-[-2px] hover:text-text aria-[current=page]:border-accent aria-[current=page]:font-medium aria-[current=page]:text-text lg:h-7.5 lg:rounded-md lg:border-0 lg:hover:bg-sunken lg:aria-[current=page]:bg-sunken"
                    >
                      {label}
                    </Link>
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      </nav>
      <div className="min-w-0 flex-1">
        <Outlet />
      </div>
    </div>
  )
}
