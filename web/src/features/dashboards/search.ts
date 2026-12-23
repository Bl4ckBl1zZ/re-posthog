import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ChartLine, LayoutDashboard, type LucideIcon, MousePointerClick, ToggleRight, Users } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import type { SearchGroup, SearchItem } from '@/components/search-list'
import { useSettled } from '@/lib/use-settled'

import { searchQuery } from './api'

/** Kinds of objects that have a page, in the order of the list. To find a new one, add it here. */
const KINDS: { type: string; label: string; icon: LucideIcon; path: (id: string) => string }[] = [
  { type: 'dashboard', label: 'Dashboards', icon: LayoutDashboard, path: (id) => `dashboard/${id}` },
  { type: 'insight', label: 'Insights', icon: ChartLine, path: (id) => `insights/${id}` },
  { type: 'feature_flag', label: 'Feature flags', icon: ToggleRight, path: (id) => `feature_flags/${id}` },
  { type: 'cohort', label: 'Cohorts', icon: Users, path: (id) => `cohorts/${id}` },
  { type: 'action', label: 'Actions', icon: MousePointerClick, path: (id) => `actions/${id}` },
]

/** What people have made in this project, for the command palette. Pages are found without the server. */
export function useFoundObjects(): { found: SearchGroup[]; onSearch: (text: string) => void } {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [text, setText] = useState('')
  const settled = useSettled(text.trim())
  const { data } = useQuery(searchQuery(teamId, settled))
  const hits = text.trim() === '' ? [] : (data?.results ?? [])
  const found = KINDS.map(({ type, label, icon, path }): SearchGroup => {
    const items = hits
      .filter((hit) => hit.type === type)
      .slice(0, 6)
      .map(
        ({ result_id, extra_fields: { key, name } }): SearchItem => ({
          value: `${type} ${result_id}`,
          label: key || name || 'Untitled',
          icon,
          run: () => void navigate({ href: `/project/${teamId}/${path(encodeURIComponent(result_id))}` }),
        }),
      )
    return { value: label, items, found: true }
  })
  return { found: found.filter(({ items }) => items.length > 0), onSearch: setText }
}
