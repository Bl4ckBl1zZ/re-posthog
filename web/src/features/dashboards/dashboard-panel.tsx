import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, FileImage, FileText, House, LayoutTemplate, ListFilter, Maximize, Palette, Pin, PinOff, Trash2, Users } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { FolderOf } from '@/app/folders'
import { useHomeChoice } from '@/app/home-choice'
import { useTeamId } from '@/app/session'
import { ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { Skeleton } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TagEditor } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import { type Dashboard, type Home, homeQuery, setHomeDashboard, setProjectDashboard } from './api'

const Discussion = lazy(async () => ({ default: (await import('@/features/discussion')).Discussion }))
const History = lazy(async () => ({ default: (await import('@/features/discussion')).History }))

export type PanelAction = 'duplicate' | 'project' | 'full' | 'colors' | 'quick filters' | 'png' | 'pdf' | 'template' | 'pin' | 'delete'

interface DashboardPanelProps {
  dashboard: Dashboard
  /** A picture is being made. */
  isExporting: boolean
  onTags: (tags: string[]) => Promise<unknown>
  onAction: (action: PanelAction) => void
}

/** What is known about a dashboard, and what is done with it less often. */
export function DashboardPanel({ dashboard, isExporting, onTags, onAction }: DashboardPanelProps) {
  const { id, name, tags, created_by: maker, created_at: madeAt, pinned, tiles } = dashboard
  const action = (label: string, icon: ReactNode, what: PanelAction, more: { danger?: boolean; disabledReason?: string } = {}) => (
    <ScenePanelAction label={label} icon={icon} onClick={() => onAction(what)} {...more} />
  )
  const noTiles = tiles.length === 0 ? { disabledReason: 'There are no tiles yet.' } : isExporting ? { disabledReason: 'The picture is being made.' } : {}
  return (
    <ScenePanel>
      <ScenePanelSection title="Tags">
        <TagEditor tags={tags} onChange={onTags} />
      </ScenePanelSection>
      <ScenePanelSection title="Folder">
        <FolderOf type="dashboard" ref={String(id)} name={name || 'Untitled'} href={`dashboard/${id}`} />
      </ScenePanelSection>
      <ScenePanelSection title="Created">
        <p className="px-1.5">
          <TimeAgo value={madeAt} />
          {maker && ` by ${maker.first_name || maker.email}`}
        </p>
      </ScenePanelSection>
      <ScenePanelSection title="Actions">
        {action('Duplicate', <Copy size={14} aria-hidden />, 'duplicate')}
        {action('Copy to another project', <Copy size={14} aria-hidden />, 'project')}
        {action(pinned ? 'Unpin' : 'Pin', pinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />, 'pin')}
        {action('Full screen', <Maximize size={14} aria-hidden />, 'full')}
        {action('Customize colours', <Palette size={14} aria-hidden />, 'colors')}
        {action('Quick filters', <ListFilter size={14} aria-hidden />, 'quick filters')}
        {action('Export as PNG', <FileImage size={14} aria-hidden />, 'png', noTiles)}
        {action('Export as PDF', <FileText size={14} aria-hidden />, 'pdf', noTiles)}
        {action('Save as dashboard template', <LayoutTemplate size={14} aria-hidden />, 'template')}
      </ScenePanelSection>
      <HomeChoice id={id} />
      <ScenePanelSection>{action('Delete dashboard', <Trash2 size={14} aria-hidden />, 'delete', { danger: true })}</ScenePanelSection>
      <Talk id={id} />
    </ScenePanel>
  )
}

/** Which dashboard stands on the page Home: for oneself, and for those who have not chosen one. */
export function useHomeDashboard() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const query = homeQuery(teamId)
  const set = useMutation({
    mutationFn: ({ id, forAll = false }: { id: number | null; forAll?: boolean }) => (forAll ? setProjectDashboard : setHomeDashboard)(teamId, id),
    onSuccess: (home: Home, { id, forAll = false }) => {
      client.setQueryData(query.queryKey, home)
      toast.success(
        id === null ? 'The home page shows no dashboard now' : forAll ? 'This is the homepage of the project now' : 'The home page shows this dashboard now',
        forAll && id !== null ? 'Unless they have chosen one of their own.' : undefined,
      )
    },
    onError: (error) => toast.error('This could not be saved', error.message),
  })
  const { data } = useQuery(query)
  return { home: data, set }
}

/** The dashboard that opens with "Home", for the one who looks. */
export function useOwnHomepage() {
  const { dashboard, setDashboard } = useHomeChoice()
  return {
    dashboard,
    /** With null, that of the project counts again. */
    choose: (id: number | null) =>
      void setDashboard(id).then(
        () => toast.success(id === null ? 'This is no longer your homepage' : 'This is your homepage now'),
        // The error is shown already.
        () => undefined,
      ),
  }
}

function HomeChoice({ id }: { id: number }) {
  const own = useOwnHomepage()
  const { home, set } = useHomeDashboard()
  const isMine = own.dashboard === id
  const isForAll = home?.project_dashboard === id
  const busy = set.isPending ? { disabledReason: 'This is being saved.' } : {}
  return (
    <ScenePanelSection title="Homepage">
      <ScenePanelAction
        icon={<House size={14} aria-hidden />}
        label={isMine ? 'No longer my homepage' : 'Set as my homepage'}
        onClick={() => own.choose(isMine ? null : id)}
      />
      <ScenePanelAction
        icon={<Users size={14} aria-hidden />}
        label={isForAll ? 'No longer the homepage of the project' : 'Set as homepage of the project'}
        onClick={() => set.mutate({ id: isForAll ? null : id, forAll: true })}
        {...busy}
      />
    </ScenePanelSection>
  )
}

function Talk({ id }: { id: number }) {
  const [tab, setTab] = useState<'discussion' | 'history'>('discussion')
  const itemId = String(id)
  return (
    <ScenePanelSection>
      <Tabs
        label="Comments and history"
        value={tab}
        onChange={setTab}
        tabs={[
          { value: 'discussion', label: 'Discussion', content: tab === 'discussion' && <Suspense fallback={<Skeleton className="h-24 w-full" />}><Discussion scope="Dashboard" itemId={itemId} /></Suspense> },
          { value: 'history', label: 'History', content: tab === 'history' && <Suspense fallback={<Skeleton className="h-24 w-full" />}><History scope="Dashboard" itemId={itemId} /></Suspense> },
        ]}
      />
    </ScenePanelSection>
  )
}
