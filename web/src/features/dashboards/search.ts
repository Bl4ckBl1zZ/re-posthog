import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import {
  Bug,
  ChartLine,
  ClipboardList,
  FlaskConical,
  LayoutDashboard,
  ListVideo,
  type LucideIcon,
  MessageSquareText,
  MousePointerClick,
  Tag,
  TestTubeDiagonal,
  ToggleRight,
  Users,
  Zap,
} from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import type { SearchGroup, SearchItem } from '@/components/search-list'
import { useSettled } from '@/lib/use-settled'

import { searchQuery } from './api'

/** Kinds of objects that have a page, in the order of the list. To find a new one, add it here. */
const KINDS: { type: string; label: string; icon: LucideIcon; path: (id: string, name: string) => string }[] = [
  { type: 'dashboard', label: 'Dashboards', icon: LayoutDashboard, path: (id) => `dashboard/${id}` },
  { type: 'insight', label: 'Insights', icon: ChartLine, path: (id) => `insights/${id}` },
  { type: 'feature_flag', label: 'Feature flags', icon: ToggleRight, path: (id) => `feature_flags/${id}` },
  { type: 'cohort', label: 'Cohorts', icon: Users, path: (id) => `cohorts/${id}` },
  { type: 'action', label: 'Actions', icon: MousePointerClick, path: (id) => `actions/${id}` },
  { type: 'session_recording_playlist', label: 'Playlists', icon: ListVideo, path: (id) => `replay/playlists/${id}` },
  { type: 'experiment', label: 'Experiments', icon: TestTubeDiagonal, path: (id) => `experiments/${id}` },
  { type: 'survey', label: 'Surveys', icon: ClipboardList, path: (id) => `surveys/${id}` },
  { type: 'early_access_feature', label: 'Early access', icon: FlaskConical, path: (id) => `early_access_features?feature=${id}` },
  { type: 'error_tracking_issue', label: 'Errors', icon: Bug, path: (id) => `error_tracking/${id}` },
  { type: 'prompt', label: 'Prompts', icon: MessageSquareText, path: (id) => `ai/prompts/${id}` },
  // They have no page of their own, so the list shows them.
  { type: 'event_definition', label: 'Events', icon: Zap, path: (_, name) => `data-management/events?q=${name}` },
  { type: 'property_definition', label: 'Properties', icon: Tag, path: (_, name) => `data-management/properties?q=${name}` },
]

/** What people have made in this project, for the command palette. Pages are found without the server. */
export function useFoundObjects(): { found: SearchGroup[]; isSearching: boolean; onSearch: (text: string) => void } {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [text, setText] = useState('')
  const settled = useSettled(text.trim())
  const { data, isFetching } = useQuery(searchQuery(teamId, settled))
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
          run: () => void navigate({ href: `/project/${teamId}/${path(encodeURIComponent(result_id), encodeURIComponent(name ?? ''))}` }),
        }),
      )
    return { value: label, items, found: true }
  })
  return { found: found.filter(({ items }) => items.length > 0), isSearching: isFetching || settled !== text.trim(), onSearch: setText }
}
