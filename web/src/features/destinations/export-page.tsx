import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate } from '@tanstack/react-router'
import { Ellipsis, Trash2 } from 'lucide-react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { IconButton } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'
import { MovedNote } from '@/components/moved-note'
import { SceneHeader, ScenePanel, ScenePanelSection } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { History } from '@/features/discussion'
import { formatDateTime } from '@/lib/format'

import { type BatchExport, deleteExport, exportKeys, exportQuery, restoreExport, updateExport } from './api'
import { ExportEditor } from './export-editor'
import { Backfills, Runs } from './export-runs'
import { KindIcon } from './gallery'
import { ExportMetrics } from './metrics'
import { authorName, StateBadge } from './parts'
import type { ExportSearch } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/batch_exports/$exportId')

const Back = () => (
  <BackLink to="/project/$teamId/destinations" memoryKey="destinations">
    Destinations
  </BackLink>
)

export function NewExportPage() {
  return (
    <>
      <SceneHeader
        name="New batch export"
        icon={<KindIcon kind="s3" />}
        description="Writes the events of each hour, day or week to a file in S3, or in a store that works like it."
        back={<Back />}
      />
      <ExportEditor saved={null} />
    </>
  )
}

export function ExportPage() {
  const teamId = useTeamId()
  const { exportId } = route.useParams()
  const found = useQuery(exportQuery(teamId, exportId))
  useRecent('batch_export', exportId, found.data?.name ?? '')
  if (found.data) return <Page saved={found.data} />
  if (found.error) return <ErrorState isPage error={found.error} onRetry={() => void found.refetch()} />
  return <LoadingState />
}

const EVERY = { hour: 'Hourly', day: 'Daily', week: 'Weekly' }

function Page({ saved }: { saved: BatchExport }) {
  const teamId = useTeamId()
  const search = route.useSearch()
  const { tab = 'settings' } = search
  const navigate = route.useNavigate()
  const go = useNavigate()
  const client = useQueryClient()
  const change = (next: ExportSearch) => void navigate({ search: { ...search, ...next }, replace: true })
  const refresh = () => client.invalidateQueries({ queryKey: exportKeys(teamId) })
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => updateExport(teamId, saved.id, { enabled }),
    onSuccess: async (_, enabled) => {
      await refresh()
      toast.success(enabled ? 'Export started' : 'Export paused')
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
  const remove = useMutation({
    mutationFn: () => deleteExport(teamId, saved.id),
    onSuccess: async () => {
      await go({ to: '/project/$teamId/destinations', params: { teamId }, search: { tab: 'exports' } })
      client.removeQueries({ queryKey: exportQuery(teamId, saved.id).queryKey })
      await refresh()
      toast.undo(`${saved.name} deleted`, () => restoreExport(teamId, saved.id).finally(refresh))
    },
    onError: (error) => toast.error('This did not work', error.message),
  })
  const part = { saved, search, change }
  return (
    <>
      <SceneHeader
        name={saved.name}
        onRename={(name) =>
          updateExport(teamId, saved.id, { name }).then((stored) => {
            client.setQueryData(exportQuery(teamId, saved.id).queryKey, stored)
            return refresh()
          })
        }
        description={`${EVERY[saved.interval]} to ${saved.bucket}`}
        icon={<KindIcon kind="s3" />}
        suffix={<StateBadge {...saved} />}
        back={<Back />}
        actions={
          <>
            <StarButton type="batch_export" ref={saved.id} name={saved.name} href={`/project/${teamId}/batch_exports/${saved.id}`} />
            <Menu align="end" trigger={<IconButton label="More" icon={<Ellipsis size={16} aria-hidden />} />}>
              <MenuItem icon={<Trash2 size={14} aria-hidden />} danger onSelect={() => remove.mutate()}>
                Delete
              </MenuItem>
            </Menu>
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="About">
          <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 px-1.5">
            <dt className="text-muted">Created</dt>
            <dd>
              <TimeAgo value={saved.created_at} /> {saved.created_by && `by ${authorName(saved.created_by)}`}
            </dd>
            <dt className="text-muted">Updated</dt>
            <dd>
              <TimeAgo value={saved.updated_at} />
            </dd>
            <dt className="text-muted">Exported until</dt>
            <dd>{formatDateTime(saved.exported_until, saved.timezone)}</dd>
          </dl>
        </ScenePanelSection>
      </ScenePanel>
      <div className="flex flex-col gap-4">
        {saved.moved_note !== null && <MovedNote note={saved.moved_note} start={() => toggle.mutate(true)} pending={toggle.isPending} />}
        {saved.disabled_reason !== null && (
          <Banner tone="danger">This export was switched off. {saved.disabled_reason} The missing files are written when you switch it on again.</Banner>
        )}
        <Tabs
          label="Parts of this export"
          value={tab}
          onChange={(next) => void navigate({ search: { tab: next === 'settings' ? undefined : next } })}
          tabs={[
            {
              value: 'settings',
              label: 'Configuration',
              content: <ExportEditor key={saved.id} saved={saved} toggle={{ run: (enabled) => toggle.mutate(enabled), isPending: toggle.isPending }} />,
            },
            {
              value: 'metrics',
              label: 'Metrics',
              content: (
                <ExportMetrics id={saved.id} range={{ date_from: search.from ?? '-7d', date_to: search.to ?? null, interval: search.interval ?? 'day' }} onRange={change} />
              ),
            },
            { value: 'runs', label: 'Runs', content: <Runs {...part} /> },
            { value: 'backfills', label: 'Backfills', content: <Backfills {...part} /> },
            { value: 'history', label: 'History', content: <History scope="BatchExport" itemId={saved.id} /> },
          ]}
        />
      </div>
    </>
  )
}
