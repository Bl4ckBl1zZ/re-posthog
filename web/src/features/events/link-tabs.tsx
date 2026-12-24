import { Link, type LinkProps } from '@tanstack/react-router'

export interface LinkTab {
  label: string
  link: LinkProps
}

const TAB =
  '-mb-px flex h-9 shrink-0 items-center border-b-2 border-transparent font-medium text-muted hover:text-text aria-[current=page]:border-accent aria-[current=page]:text-text'

/** Pages that belong together, above the title of each. */
export function LinkTabs({ label, tabs }: { label: string; tabs: readonly LinkTab[] }) {
  return (
    <nav aria-label={label} className="mb-3 flex gap-4 overflow-x-auto border-b border-line">
      {tabs.map(({ label: name, link }) => (
        // Each list has its own search, which must not take the mark away.
        <Link key={name} {...link} activeOptions={{ exact: true, includeSearch: false }} className={TAB}>
          {name}
        </Link>
      ))}
    </nav>
  )
}

export function ActivityTabs({ teamId }: { teamId: number }) {
  const params = { teamId }
  return (
    <LinkTabs
      label="Activity"
      tabs={[
        { label: 'Explore', link: { to: '/project/$teamId/activity/explore', params } },
        { label: 'Sessions', link: { to: '/project/$teamId/activity/sessions', params } },
        { label: 'Live', link: { to: '/project/$teamId/activity/live', params } },
      ]}
    />
  )
}
