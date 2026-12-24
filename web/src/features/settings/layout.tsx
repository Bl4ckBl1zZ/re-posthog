import { Link, Outlet, useRouterState } from '@tanstack/react-router'
import { ChevronDown, ChevronRight, ExternalLink, List, Search } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { cx } from '@/lib/cx'

import { searchSettings, type Section, SECTIONS } from './sections'

const LEVELS = [...new Set(SECTIONS.map(({ level }) => level))]

const ENTRY =
  'flex h-7.5 w-full items-center gap-1.5 rounded-md px-2 text-left text-[0.8125rem] outline-offset-[-2px] hover:bg-sunken'

function Folder({ label, isNested = false, children }: { label: string; isNested?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(true)
  const Icon = open ? ChevronDown : ChevronRight
  return (
    <li className={cx(isNested && 'pl-4')}>
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className={cx(ENTRY, 'font-semibold')}>
        <Icon size={14} className="shrink-0 text-muted" aria-hidden />
        <span className="truncate">{label}</span>
      </button>
      {open && <ul className="flex flex-col gap-px py-0.5">{children}</ul>}
    </li>
  )
}

function Entry({ section, onOpen }: { section: Section; onOpen: () => void }) {
  const teamId = useTeamId()
  const isElsewhere = !section.to.startsWith('/project/$teamId/settings/')
  return (
    <li className={section.group ? 'pl-8' : 'pl-4'}>
      <Link
        to={section.to}
        params={{ teamId }}
        onClick={onOpen}
        activeOptions={{ includeHash: false, exact: true }}
        className={cx(ENTRY, 'aria-[current=page]:bg-sunken aria-[current=page]:font-bold')}
      >
        <span className="min-w-0 flex-1 truncate">{section.label}</span>
        {isElsewhere && <ExternalLink size={12} className="shrink-0 text-muted" aria-hidden />}
      </Link>
    </li>
  )
}

function Tree({ onOpen }: { onOpen: () => void }) {
  return (
    <ul className="flex flex-col gap-px p-1">
      {LEVELS.map((level) => {
        const sections = SECTIONS.filter((section) => section.level === level)
        const products = sections.filter(({ group }) => group === 'Products')
        const first = products[0]
        return (
          <Folder key={level} label={level}>
            {sections.map((section) => {
              if (section === first) {
                return (
                  <Folder key="products" label="Products" isNested>
                    {products.map((product) => (
                      <Entry key={product.to} section={product} onOpen={onOpen} />
                    ))}
                  </Folder>
                )
              }
              return section.group ? null : <Entry key={section.to} section={section} onOpen={onOpen} />
            })}
          </Folder>
        )
      })}
    </ul>
  )
}

function Found({ search, onOpen }: { search: string; onOpen: () => void }) {
  const teamId = useTeamId()
  const found = searchSettings(search)
  if (found.length === 0) return <p className="p-3 text-muted">No settings found</p>
  return (
    <div className="flex flex-col gap-2 p-1">
      {found.map(({ section, settings }) => (
        <section key={section.to} aria-label={`${section.label}, ${section.level}`}>
          <h2 className="px-2 py-1 text-xs text-muted">
            {section.label} ({section.level})
          </h2>
          <ul>
            {settings.map(({ id, title }) => (
              <li key={id}>
                <Link to={section.to} params={{ teamId }} {...(id !== '' && { hash: id })} onClick={onOpen} className={ENTRY}>
                  <span className="truncate">{title}</span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  )
}

/** All sections, or what the search finds in them. */
function Navigation({ onOpen = () => undefined }: { onOpen?: () => void }) {
  const [search, setSearch] = useState('')
  const list = useRef<HTMLDivElement>(null)
  const path = useRouterState({ select: (state) => state.location.pathname })
  // The open section can be out of sight in a long menu.
  useEffect(() => {
    const box = list.current
    const current = box?.querySelector<HTMLElement>('[aria-current=page]')
    if (!box || !current) return
    const { top, bottom } = current.getBoundingClientRect()
    const frame = box.getBoundingClientRect()
    if (top < frame.top || bottom > frame.bottom) box.scrollTop += top - frame.top - frame.height / 2
  }, [path])
  return (
    <>
      <div className="relative shrink-0 border-b border-line p-1">
        <Input
          type="search"
          aria-label="Search settings"
          placeholder="Search settings…"
          value={search}
          onValueChange={setSearch}
          onKeyDown={(event) => {
            if (event.key === 'Escape' && search !== '') {
              event.stopPropagation()
              setSearch('')
            }
            if (event.key === 'Enter' || event.key === 'ArrowDown') {
              const link = list.current?.querySelector<HTMLElement>('a')
              if (!link || search.trim() === '') return
              event.preventDefault()
              if (event.key === 'Enter') link.click()
              else link.focus()
            }
          }}
        />
        {search === '' && <Search size={14} className="pointer-events-none absolute top-3 right-3.5 text-muted" aria-hidden />}
      </div>
      <nav
        ref={list}
        aria-label="Settings"
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain"
        onKeyDown={(event) => {
          if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
          const all = [...event.currentTarget.querySelectorAll<HTMLElement>('a, button')]
          const next = all[all.indexOf(document.activeElement as HTMLElement) + (event.key === 'ArrowDown' ? 1 : -1)]
          if (!next) return
          event.preventDefault()
          next.focus()
        }}
      >
        {search.trim() === '' ? <Tree onOpen={onOpen} /> : <Found search={search} onOpen={onOpen} />}
      </nav>
    </>
  )
}

/** A menu with a search next to the open section. On small screens a button opens it. */
export function SettingsLayout() {
  const [open, setOpen] = useState(false)
  return (
    <div className="flex flex-col gap-4 md:flex-row md:items-start md:gap-8">
      <div className="sticky top-5 hidden max-h-[calc(100dvh-6rem)] w-64 shrink-0 flex-col rounded-md border border-line bg-surface md:flex">
        <Navigation />
      </div>
      <div className="md:hidden">
        <Button icon={<List size={16} aria-hidden />} onClick={() => setOpen(true)}>
          Settings menu
        </Button>
        <Dialog open={open} onOpenChange={setOpen} title="Settings" size="sm">
          <div className="-m-4 flex max-h-[calc(100dvh-12rem)] flex-col">
            {open && <Navigation onOpen={() => setOpen(false)} />}
          </div>
        </Dialog>
      </div>
      <div className="min-w-0 flex-1 pb-32">
        <Outlet />
      </div>
    </div>
  )
}
