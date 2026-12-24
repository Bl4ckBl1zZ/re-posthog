import { useQuery } from '@tanstack/react-query'
import { useRouterState } from '@tanstack/react-router'
import { CircleQuestionMark, Folder, House, LayoutGrid, type LucideIcon, Search, Settings2, Star } from 'lucide-react'
import { type ReactNode, useEffect, useRef } from 'react'

import { IconButton } from '@/components/button'
import { Tooltip } from '@/components/tooltip'
import { environmentQuery } from '@/features/settings/api'
import { QuickStartButton } from '@/features/settings/quick-start'
import { cx } from '@/lib/cx'

import { AccountMenu } from './account-menu'
import { isAllOpen, sidebarTab } from './files-state'
import { FilesTab } from './files-tab'
import { HelpMenu } from './help-menu'
import { useHomeChoice } from './home-choice'
import { NAV_FOOTER, NAV_GROUPS, NAV_TOP, type NavItem } from './nav'
import { openInFrame } from './open'
import { belowProject, inProject } from './place'
import { usePrefs } from './prefs'
import { itemsOf, lookOf, pathOf, productAt, productOf, starOf } from './products'
import { Section } from './section'
import { useMe, useTeamId } from './session'
import { linkEntries, SideLink, SideRow, SMALL_BUTTON } from './side-row'
import { useStars } from './star'
import { StarredList } from './starred-list'

const isMac = /Mac|iPhone|iPad/.test(navigator.userAgent)
export const SEARCH_KEYS = isMac ? 'Cmd K' : 'Ctrl K'

const useHere = () => useRouterState({ select: (state) => belowProject(state.location.pathname) })

/** Whether the open page belongs to an entry of the sidebar. */
function isIn(here: string, item: NavItem) {
  const path = pathOf(item)
  // Of several that fit, only the closest: SQL variables have an entry of their own below the definitions.
  const product = productOf(here)
  if (product && productAt(path) === item) return product === item
  return here === path || here.startsWith(`${path}/`) || (item.covers ?? []).some((begin) => here.startsWith(begin))
}

/** Stars a page when somebody first opens it, if they have asked for that. */
export function useAutoStar() {
  const here = useHere()
  const { prefs, change } = usePrefs()
  const stars = useStars()
  const product = productOf(here)
  const isNew = prefs.autoStar && product !== undefined && !stars.isLoading && !stars.error && !prefs.seen.includes(pathOf(product))
  const latest = useRef(() => {})
  useEffect(() => {
    latest.current = () => {
      if (!product) return
      void change({ seen: [...prefs.seen, pathOf(product)] })
      if (!stars.find({ type: 'page', ref: pathOf(product) })) stars.toggle(starOf(product))
    }
  })
  useEffect(() => {
    if (!isNew) return
    // Passing through is no use.
    const timer = setTimeout(() => latest.current(), 5000)
    return () => clearTimeout(timer)
  }, [isNew, here])
}

/** The whole sidebar: menu and search on top, then the tab that is open, then settings and help. */
export function Sidebar({ hasClose = false }: { /** Leaves room for the button of the drawer. */ hasClose?: boolean }) {
  const tab = sidebarTab.use()
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2 p-2">
      <div className={cx('flex items-center gap-1', hasClose && 'pr-9')}>
        <div className="min-w-0 flex-1">
          <AccountMenu />
        </div>
        <Tooltip content={`Search (${SEARCH_KEYS})`} side="right">
          <button type="button" aria-label="Search" onClick={() => openInFrame('palette')} className="flex size-8 shrink-0 items-center justify-center rounded-md text-muted hover:bg-sunken hover:text-text pointer-coarse:size-10">
            <Search size={16} aria-hidden />
          </button>
        </Tooltip>
      </div>
      <div role="group" aria-label="Contents of the sidebar" className="flex gap-0.5 rounded-md bg-sunken p-0.5">
        <TabButton icon={LayoutGrid} label="Apps" value="apps" current={tab} />
        <TabButton icon={Folder} label="Files" value="files" current={tab} />
      </div>
      <nav aria-label="Main" className="flex min-h-0 flex-1 flex-col gap-2">
        {tab === 'files' ? <FilesTab /> : <AppsTab />}
        <Footer />
      </nav>
    </div>
  )
}

function TabButton({ icon: Icon, label, value, current }: { icon: LucideIcon; label: string; value: string; current: string }) {
  const isOpen = value === 'files' ? current === 'files' : current !== 'files'
  return (
    <button
      type="button"
      aria-pressed={isOpen}
      onClick={() => sidebarTab.set(value)}
      className="flex h-6.5 flex-1 items-center justify-center gap-1.5 rounded-sm text-xs font-medium text-muted hover:text-text aria-pressed:bg-surface aria-pressed:text-text aria-pressed:shadow-xs pointer-coarse:h-9"
    >
      <Icon size={13} aria-hidden />
      {label}
    </button>
  )
}

function AppsTab() {
  const entries = useRef<HTMLDivElement>(null)
  const { is_staff: isInstanceAdmin = false } = useMe()
  useEffect(() => {
    entries.current?.querySelector('[aria-current=page]')?.scrollIntoView({ block: 'nearest' })
  }, [])
  return (
    // Settings and help stay in sight on low screens. What fades out says that there is more below.
    <div ref={entries} className="-mx-2 flex min-h-0 flex-1 scroll-pt-8 scroll-pb-14 flex-col gap-3 overflow-y-auto mask-b-from-[calc(100%-1.5rem)] px-2 pt-0.5 pb-6">
      <ul className="flex flex-col gap-px">
        <HomeRow />
        {itemsOf(NAV_TOP, isInstanceAdmin)
          .filter((item) => pathOf(item) !== 'home')
          .map((item) => (
            <PageRow key={item.to} item={item} />
          ))}
      </ul>
      <Section title="Starred">
        <StarredList />
      </Section>
      <Section title="All products" state={isAllOpen}>
        <div className="flex flex-col gap-3 pt-0.5">
          {NAV_GROUPS.map((group) => (
            <div key={group.label}>
              <h3 className="px-2 pb-1 text-xs text-muted">{group.label}</h3>
              <ul className="flex flex-col gap-px">
                {itemsOf(group.features, isInstanceAdmin).map((item) => (
                  <PageRow key={item.to} item={item} canStar />
                ))}
              </ul>
            </div>
          ))}
        </div>
      </Section>
    </div>
  )
}

/** Home opens the page that this person has chosen for it. */
function HomeRow() {
  const teamId = useTeamId()
  const here = useHere()
  const { path } = useHomeChoice()
  return (
    <SideRow
      icon={House}
      label="Home"
      href={inProject(teamId, path)}
      isCurrent={here === path || here === 'home'}
      extra={
        <button type="button" aria-label="Customise sidebar" title="Customise sidebar" onClick={() => openInFrame('customize')} className={SMALL_BUTTON}>
          <Settings2 size={14} aria-hidden />
        </button>
      }
    />
  )
}

function PageRow({ item, canStar = false }: { item: NavItem; canStar?: boolean }) {
  const teamId = useTeamId()
  const here = useHere()
  const stars = useStars()
  const href = inProject(teamId, pathOf(item))
  const isStarred = canStar && stars.find({ type: 'page', ref: pathOf(item) }) !== undefined
  const toggle = () => stars.toggle(starOf(item))
  return (
    <SideRow
      icon={item.icon}
      label={item.label}
      href={href}
      isCurrent={isIn(here, item)}
      {...(canStar && {
        extra: (
          <button
            type="button"
            aria-label={`${isStarred ? 'Remove' : 'Add'} ${item.label} ${isStarred ? 'from' : 'to'} starred`}
            aria-pressed={isStarred}
            onClick={toggle}
            className={SMALL_BUTTON}
          >
            <Star size={13} className={isStarred ? 'fill-current text-warning' : undefined} aria-hidden />
          </button>
        ),
        menu: [...linkEntries(href), { label: isStarred ? 'Remove from starred' : 'Add to starred', icon: <Star size={14} aria-hidden />, separator: true, onSelect: toggle }],
      })}
    />
  )
}

/** What is left of the first steps. Projects that were there before the steps existed never see it. */
function QuickStart() {
  const settings = useQuery(environmentQuery(useTeamId())).data?.settings
  if (settings?.onboarding_done !== true && !Array.isArray(settings?.onboarding_products)) return null
  return (
    <li className="px-2 pb-1.5 empty:hidden">
      <QuickStartButton />
    </li>
  )
}

function Footer() {
  const { is_staff: isInstanceAdmin = false } = useMe()
  return (
    <ul className="flex flex-col gap-px border-t border-line pt-2">
      <QuickStart />
      {itemsOf(NAV_FOOTER, isInstanceAdmin).map((item) => (
        <PageRow key={item.to} item={item} />
      ))}
      <li>
        <HelpMenu
          trigger={
            <button
              type="button"
              className="flex h-7.5 w-full items-center gap-2 rounded-md px-2 text-left text-muted hover:bg-sunken hover:text-text data-popup-open:bg-sunken pointer-coarse:h-10"
            >
              <CircleQuestionMark size={15} aria-hidden />
              Help
            </button>
          }
        />
      </li>
    </ul>
  )
}

/** The closed sidebar: only pictures. `onOpen` shows all of it over the page, for once. */
export function Rail({ onOpen }: { onOpen: (tab?: 'apps' | 'files') => void }) {
  const teamId = useTeamId()
  const here = useHere()
  const { is_staff: isInstanceAdmin = false } = useMe()
  const { path: home } = useHomeChoice()
  const { items: stars } = useStars()
  const all = NAV_GROUPS.flatMap((group) => itemsOf(group.features, isInstanceAdmin))
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center gap-2 py-2">
      <AccountMenu isSmall />
      <IconButton label={`Search (${SEARCH_KEYS})`} icon={<Search size={16} aria-hidden />} onClick={() => openInFrame('palette')} />
      <IconButton label="Apps" icon={<LayoutGrid size={16} aria-hidden />} onClick={() => onOpen('apps')} />
      <IconButton label="Files" icon={<Folder size={16} aria-hidden />} onClick={() => onOpen('files')} />
      <nav aria-label="Main" className="flex min-h-0 w-full flex-1 flex-col items-center gap-px border-t border-line pt-2">
        <ul className="flex min-h-0 w-full flex-1 flex-col items-center gap-px overflow-y-auto [scrollbar-width:none]">
          <RailLink icon={House} label="Home" href={inProject(teamId, home)} isCurrent={here === home || here === 'home'} />
          {stars.length > 0
            ? stars.map((star) => {
                const { name, icon } = lookOf(star)
                if (star.type === 'folder') return null
                const page = star.type === 'page' ? productAt(star.ref) : undefined
                return (
                  <RailLink
                    key={star.id}
                    icon={icon}
                    label={name}
                    href={inProject(teamId, star.href)}
                    isCurrent={page ? isIn(here, page) : here === star.href}
                  />
                )
              })
            : all.map((item) => <RailLink key={item.to} icon={item.icon} label={item.label} href={inProject(teamId, pathOf(item))} isCurrent={isIn(here, item)} />)}
        </ul>
        <ul className="flex w-full flex-col items-center gap-px border-t border-line pt-2">
          {itemsOf(NAV_FOOTER, isInstanceAdmin).map((item) => (
            <RailLink key={item.to} icon={item.icon} label={item.label} href={inProject(teamId, pathOf(item))} isCurrent={isIn(here, item)} />
          ))}
          <li>
            <HelpMenu trigger={<IconButton label="Help" icon={<CircleQuestionMark size={16} aria-hidden />} />} />
          </li>
        </ul>
      </nav>
    </div>
  )
}

function RailLink({ icon: Icon, label, href, isCurrent }: { icon: LucideIcon; label: ReactNode; href: string; isCurrent: boolean }) {
  return (
    <li>
      <Tooltip content={label} side="right">
        {/* The tooltip needs an element that takes what it gives. */}
        <span className="flex">
          <SideLink
            href={href}
            isCurrent={isCurrent}
            className="flex size-8 items-center justify-center rounded-md text-muted hover:bg-sunken hover:text-text aria-[current=page]:bg-accent-soft aria-[current=page]:text-accent"
          >
            <Icon size={16} aria-hidden />
            <span className="sr-only">{label}</span>
          </SideLink>
        </span>
      </Tooltip>
    </li>
  )
}
