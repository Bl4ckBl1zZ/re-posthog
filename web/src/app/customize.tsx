import { useQuery } from '@tanstack/react-query'
import { Star } from 'lucide-react'
import { useState } from 'react'

import { Dialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { homeQuery } from '@/features/dashboards/api'

import { useHomeChoice } from './home-choice'
import { NAV_GROUPS } from './nav'
import { type HomeChoice, usePrefs } from './prefs'
import { itemsOf, PRODUCTS, pathOf, productOf, starOf } from './products'
import { belowProject } from './place'
import { useTeamId } from './session'
import { useStars } from './star'

const HOMES = [
  { value: 'launchpad', label: 'Home', description: 'Dashboards, what you used last and the numbers of the project' },
  { value: 'search', label: 'Search', description: 'A page with the search' },
  { value: 'dashboard', label: 'Dashboard', description: 'A dashboard of this project' },
] as const
const SHARED = 'shared'

/** What the sidebar shows and which page "Home" opens, for one person. */
export function CustomizeDialog({ onClose }: { onClose: () => void }) {
  const teamId = useTeamId()
  const { prefs, change } = usePrefs()
  const { setDashboard } = useHomeChoice()
  const home = useQuery({ ...homeQuery(teamId), enabled: prefs.home === 'dashboard' })
  const stars = useStars()
  const [search, setSearch] = useState('')
  const words = search.trim().toLowerCase()
  const groups = NAV_GROUPS.map(({ label, features }) => ({
    label,
    items: itemsOf(features, false).filter((item) => `${item.label} ${item.keywords ?? ''}`.toLowerCase().includes(words)),
  })).filter(({ items }) => items.length > 0)
  const own = prefs.dashboards[teamId]
  const shared = home.data?.dashboards.find(({ id }) => id === home.data.primary_dashboard)
  const dashboards = home.data?.dashboards ?? []

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title="Customise sidebar" description="Only you see these changes. They are the same in all of your browsers.">
      <div className="flex flex-col gap-6">
        <section aria-label="Home page" className="flex flex-col gap-2">
          <h3 className="font-semibold">Home page</h3>
          <p className="text-xs text-muted">The page that opens when you choose Home.</p>
          <Select aria-label="Home page" options={HOMES} value={prefs.home} onChange={(next: HomeChoice) => void change({ home: next })} />
          {prefs.home === 'dashboard' && (
            <>
              <Select
                aria-label="Dashboard"
                options={[
                  { value: SHARED, label: shared ? `That of the project: ${shared.name || 'Untitled'}` : 'That of the project' },
                  ...(own !== undefined && !dashboards.some(({ id }) => id === own) ? [{ value: String(own), label: `Dashboard ${own}` }] : []),
                  ...dashboards.map(({ id, name }) => ({ value: String(id), label: name || 'Untitled' })),
                ]}
                value={own === undefined ? SHARED : String(own)}
                onChange={(next) => {
                  if (next !== SHARED) return void setDashboard(Number(next))
                  const { [teamId]: _own, ...others } = prefs.dashboards
                  void change({ dashboards: others })
                }}
              />
              {own === undefined && home.data?.primary_dashboard === null && (
                <p className="text-xs text-muted">The project has none yet, so Home stays as it is. Choose one here, or one for everybody in the menu of a dashboard.</p>
              )}
            </>
          )}
        </section>

        <section aria-label="Starred" className="flex flex-col gap-2">
          <h3 className="font-semibold">Starred</h3>
          <p className="text-xs text-muted">
            Star the pages that you want at the top of your sidebar. Drag them there to change their order, and close “All products” to see nothing else.
          </p>
          <Switch
            label="Star pages when I begin to use them"
            checked={prefs.autoStar}
            onChange={(autoStar) => {
              // What is open or starred now is no news.
              const here = productOf(belowProject(window.location.pathname))
              const known = PRODUCTS.map(pathOf).filter((path) => stars.find({ type: 'page', ref: path }))
              void change({ autoStar, seen: [...new Set([...prefs.seen, ...known, ...(here ? [pathOf(here)] : [])])] })
            }}
          />
          <Input aria-label="Search pages" placeholder="Search pages" value={search} onValueChange={setSearch} />
          {groups.length === 0 && <p className="text-muted">No page has this name. Try another one.</p>}
          {groups.map(({ label, items }) => (
            <section key={label} aria-label={label}>
              <h4 className="pt-1 pb-1.5 text-xs text-muted">{label}</h4>
              <ul className="grid grid-cols-2 gap-1.5 sm:grid-cols-3">
                {items.map((item) => {
                  const isStarred = stars.find({ type: 'page', ref: pathOf(item) }) !== undefined
                  return (
                    <li key={item.to}>
                      <button
                        type="button"
                        aria-pressed={isStarred}
                        onClick={() => stars.toggle(starOf(item))}
                        className="flex h-9 w-full items-center gap-2 rounded-md border border-line px-2 text-left hover:bg-sunken aria-pressed:border-accent aria-pressed:bg-accent-soft pointer-coarse:h-11"
                      >
                        <item.icon size={15} className="shrink-0 text-muted" aria-hidden />
                        <span className="min-w-0 flex-1 truncate">{item.label}</span>
                        <Star size={13} className={isStarred ? 'shrink-0 fill-current text-warning' : 'shrink-0 text-muted opacity-40'} aria-hidden />
                      </button>
                    </li>
                  )
                })}
              </ul>
            </section>
          ))}
        </section>
      </div>
    </Dialog>
  )
}
