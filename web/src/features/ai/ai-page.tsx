import { useNavigate } from '@tanstack/react-router'
import { BotMessageSquare, Cable, LayoutDashboard, MessageSquareCode } from 'lucide-react'
import type { ReactNode } from 'react'

import { useMutation } from '@/api/mutation'
import { Button, LinkButton } from '@/components/button'
import { SceneHeader } from '@/components/scene'
import { Tabs } from '@/components/tabs'
import { useShortcut } from '@/lib/shortcuts'

import { ownDashboard } from './api'
import { DashboardTab } from './dashboard-tab'
import { FilterRow } from './filter-row'
import { tiles } from './insights'
import { ErrorsTab, FeedbackTab, GenerationsTab, ToolsTab, TracesTab, UsersTab } from './lists'
import type { View } from './routes'
import { SessionsTab } from './sessions-tab'
import { type AiState, useAi } from './state'

const LABELS: Record<View, string> = {
  overview: 'Dashboard',
  traces: 'Traces',
  generations: 'Generations',
  sessions: 'Sessions',
  users: 'Users',
  errors: 'Errors',
  tools: 'Tools',
  feedback: 'Feedback',
}

export function AiPage() {
  const ai = useAi()
  const { teamId, view, change } = ai
  /** The filters stay. What is open, the order and the search belong to one list. */
  const go = (next: View) =>
    change({
      view: next === 'overview' ? undefined : next,
      sort: undefined,
      asc: undefined,
      search: undefined,
      session: undefined,
      trace: undefined,
      event: undefined,
    })
  useShortcut('1', 'Dashboard', () => go('overview'), { group: 'AI observability' })
  useShortcut('2', 'Traces', () => go('traces'), { group: 'AI observability' })
  useShortcut('3', 'Generations', () => go('generations'), { group: 'AI observability' })
  useShortcut('4', 'Users', () => go('users'), { group: 'AI observability' })
  useShortcut('5', 'Errors', () => go('errors'), { group: 'AI observability' })

  const contents: Record<View, () => ReactNode> = {
    overview: () => (
      <>
        <FilterRow ai={ai} />
        <DashboardTab ai={ai} />
      </>
    ),
    traces: () => <TracesTab ai={ai} />,
    generations: () => <GenerationsTab ai={ai} />,
    sessions: () => <SessionsTab ai={ai} />,
    users: () => <UsersTab ai={ai} />,
    errors: () => <ErrorsTab ai={ai} />,
    tools: () => <ToolsTab ai={ai} />,
    feedback: () => <FeedbackTab ai={ai} />,
  }
  return (
    <>
      <SceneHeader
        name="AI observability"
        icon={<BotMessageSquare size={18} aria-hidden />}
        description="What your app asks AI models, what they answer, and what it costs."
        actions={
          <>
            {view === 'overview' && <EditDashboard ai={ai} />}
            <LinkButton size="sm" to="/project/$teamId/ai/prompts" params={{ teamId }} icon={<MessageSquareCode size={14} aria-hidden />}>
              Prompts
            </LinkButton>
            <LinkButton size="sm" to="/project/$teamId/ai/mcp" params={{ teamId }} icon={<Cable size={14} aria-hidden />}>
              Connect an assistant
            </LinkButton>
          </>
        }
      />
      <Tabs
        label="Views"
        value={view}
        onChange={go}
        tabs={(Object.keys(LABELS) as View[]).map((value) => ({ value, label: LABELS[value], content: value === view ? contents[value]() : null }))}
      />
    </>
  )
}

/** The page itself is the same for everybody. A dashboard of the project can be changed. */
function EditDashboard({ ai }: { ai: AiState }) {
  const navigate = useNavigate()
  const make = useMutation({
    mutationFn: () =>
      ownDashboard(
        ai.teamId,
        tiles({ filters: { date_from: '-7d', date_to: null }, search: {}, withoutTests: ai.withoutTests }).map(({ name, query }) => ({ name, query: { kind: 'InsightVizNode', source: query } })),
      ),
    onSuccess: (dashboardId) => navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId: ai.teamId, dashboardId } }),
  })
  return (
    <Button size="sm" loading={make.isPending} icon={<LayoutDashboard size={14} aria-hidden />} onClick={() => make.mutate()}>
      Edit dashboard
    </Button>
  )
}
