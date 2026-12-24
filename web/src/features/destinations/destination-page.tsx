import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate } from '@tanstack/react-router'
import { Copy, Ellipsis, FolderInput, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { FolderOf, MoveToFolder } from '@/app/folders'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { MovedNote } from '@/components/moved-note'
import { SceneHeader, ScenePanel, ScenePanelSection } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { History } from '@/features/discussion'

import {
  deleteDestination,
  type Destination,
  destinationKeys,
  destinationQuery,
  duplicateDestination,
  restoreDestination,
  templatesQuery,
  updateDestination,
} from './api'
import { Deliveries } from './deliveries'
import { Editor } from './editor'
import { KindIcon } from './gallery'
import { DestinationMetrics } from './metrics'
import { authorName, StateBadge } from './parts'
import type { DestinationSearch } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/destinations/$destinationId')

export function DestinationPage() {
  const teamId = useTeamId()
  const { destinationId } = route.useParams()
  const templates = useQuery(templatesQuery(teamId))
  const destination = useQuery(destinationQuery(teamId, destinationId))
  const { data: saved } = destination
  useRecent('destination', destinationId, saved?.name ?? '')
  const failed = destination.error ?? templates.error
  if (failed && !saved) {
    return (
      <ErrorState
        isPage
        error={failed}
        onRetry={() => {
          void destination.refetch()
          void templates.refetch()
        }}
      />
    )
  }
  if (!saved || !templates.data) return <LoadingState />
  return <Page saved={saved} template={templates.data.find(({ id }) => id === saved.template_id)} />
}

function Page({ saved, template }: { saved: Destination; template: Parameters<typeof Editor>[0]['template'] | undefined }) {
  const teamId = useTeamId()
  const search = route.useSearch()
  const { tab = 'settings' } = search
  const go = useNavigate()
  const navigate = route.useNavigate()
  const client = useQueryClient()
  const [isMoving, setMoving] = useState(false)
  const href = `/project/${teamId}/destinations/${saved.id}`
  const change = (next: DestinationSearch) => void navigate({ search: { ...search, ...next }, replace: true })
  const refresh = () => client.invalidateQueries({ queryKey: destinationKeys(teamId) })
  const onError = (error: Error) => toast.error('This did not work', error.message)
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => updateDestination(teamId, saved.id, { enabled }),
    onSuccess: async (_, enabled) => {
      await refresh()
      toast.success(enabled ? 'Destination started' : 'Destination paused')
    },
    onError,
  })
  const describe = (change: { name?: string; description?: string }) =>
    updateDestination(teamId, saved.id, change).then((stored) => {
      client.setQueryData(destinationQuery(teamId, saved.id).queryKey, stored)
      return refresh()
    })
  const duplicate = useMutation({
    mutationFn: () => duplicateDestination(teamId, saved.id),
    onSuccess: async ({ id }) => {
      await refresh()
      toast.success('Duplicated', 'The copy is paused.')
      await go({ to: '/project/$teamId/destinations/$destinationId', params: { teamId, destinationId: id }, search: {} })
    },
    onError,
  })
  const remove = useMutation({
    mutationFn: () => deleteDestination(teamId, saved.id),
    onSuccess: async () => {
      await go({ to: '/project/$teamId/destinations', params: { teamId }, search: {} })
      client.removeQueries({ queryKey: destinationQuery(teamId, saved.id).queryKey })
      await refresh()
      toast.undo(`${saved.name} deleted`, () => restoreDestination(teamId, saved.id).finally(refresh))
    },
    onError,
  })
  return (
    <>
      <SceneHeader
        name={saved.name}
        onRename={(name) => describe({ name })}
        description={saved.description}
        onDescribe={(description) => describe({ description })}
        icon={<KindIcon kind={saved.template_id} />}
        suffix={<StateBadge {...saved} />}
        back={
          <BackLink to="/project/$teamId/destinations" memoryKey="destinations">
            Destinations
          </BackLink>
        }
        actions={
          <>
            <StarButton type="destination" ref={saved.id} name={saved.name} href={href} />
            <Menu align="end" trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
              <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => duplicate.mutate()}>
                Duplicate
              </MenuItem>
              <MenuItem icon={<FolderInput size={14} aria-hidden />} onSelect={() => setMoving(true)}>
                Move to…
              </MenuItem>
              <MenuSeparator />
              <MenuItem icon={<Trash2 size={14} aria-hidden />} danger onSelect={() => remove.mutate()}>
                Delete
              </MenuItem>
            </Menu>
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Folder">
          <FolderOf type="destination" ref={saved.id} name={saved.name} href={href} />
        </ScenePanelSection>
        <ScenePanelSection title="About">
          <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 px-1.5">
            <dt className="text-muted">Kind</dt>
            <dd>{template?.name ?? saved.template_id}</dd>
            <dt className="text-muted">Created</dt>
            <dd>
              <TimeAgo value={saved.created_at} /> {saved.created_by && `by ${authorName(saved.created_by)}`}
            </dd>
            <dt className="text-muted">Updated</dt>
            <dd>
              <TimeAgo value={saved.updated_at} />
            </dd>
          </dl>
        </ScenePanelSection>
      </ScenePanel>
      <MoveToFolder type="destination" ref={saved.id} open={isMoving} onClose={() => setMoving(false)} />
      <div className="flex flex-col gap-4">
        {saved.moved_note !== null && <MovedNote note={saved.moved_note} start={() => toggle.mutate(true)} pending={toggle.isPending} />}
        {saved.disabled_reason !== null && (
          <Banner tone="danger">
            This destination was switched off. {saved.disabled_reason} Events since then are not sent. What was waiting is sent if you switch it on again within 7 days.
          </Banner>
        )}
        <Tabs
          label="Parts of this destination"
          value={tab}
          onChange={(next) => void navigate({ search: { tab: next === 'settings' ? undefined : next } })}
          tabs={[
            {
              value: 'settings',
              label: 'Configuration',
              content: template ? (
                <Editor key={saved.id} template={template} saved={saved} toggle={{ run: (enabled) => toggle.mutate(enabled), isPending: toggle.isPending }} />
              ) : (
                <Banner tone="danger">This kind of destination does not exist any more.</Banner>
              ),
            },
            {
              value: 'metrics',
              label: 'Metrics',
              content: (
                <DestinationMetrics
                  id={saved.id}
                  range={{ date_from: search.from ?? '-7d', date_to: search.to ?? null, interval: search.interval ?? 'day' }}
                  onRange={change}
                />
              ),
            },
            { value: 'deliveries', label: 'Invocations', content: <Deliveries destination={saved} /> },
            { value: 'history', label: 'History', content: <History scope="HogFunction" itemId={saved.id} /> },
          ]}
        />
      </div>
    </>
  )
}
