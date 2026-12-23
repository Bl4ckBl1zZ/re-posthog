import { Plus, X } from 'lucide-react'

import { IconButton } from '@/components/button'
import { cx } from '@/lib/cx'

import { isChanged, type SqlTab } from './store'

interface TabBarProps {
  tabs: readonly SqlTab[]
  active: string
  onSelect: (id: string) => void
  onClose: (tab: SqlTab) => void
  onAdd: () => void
}

/** Open queries. These are buttons and no tabs for screen readers, as a tab cannot have a button to close it. */
export function TabBar({ tabs, active, onSelect, onClose, onAdd }: TabBarProps) {
  return (
    <nav aria-label="Open queries" className="mb-3 flex items-end gap-1 border-b border-line">
      <ul className="flex min-w-0 overflow-x-auto">
        {tabs.map((tab) => {
          const isActive = tab.id === active
          const changed = isChanged(tab)
          return (
            <li
              key={tab.id}
              className={cx(
                'flex h-9 shrink-0 items-center border-b-2 pr-1',
                isActive ? 'border-accent text-text' : 'border-transparent text-muted',
              )}
            >
              <button
                type="button"
                aria-current={isActive ? 'page' : undefined}
                onClick={() => onSelect(tab.id)}
                className="h-full max-w-56 truncate px-2 font-medium outline-offset-[-2px] hover:text-text"
              >
                {tab.title}
                {changed && (
                  <span title="Not saved">
                    <span aria-hidden> •</span>
                    <span className="sr-only"> (not saved)</span>
                  </span>
                )}
              </button>
              <IconButton size="sm" label={`Close ${tab.title}`} icon={<X size={12} aria-hidden />} onClick={() => onClose(tab)} />
            </li>
          )
        })}
      </ul>
      <div className="flex h-9 items-center">
        <IconButton size="sm" label="New query" icon={<Plus size={14} aria-hidden />} onClick={onAdd} />
      </div>
    </nav>
  )
}
