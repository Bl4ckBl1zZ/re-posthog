import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Plug, Unplug } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { IconButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import { describeAccess } from './access'
import { appsQuery, type ConnectedApp, disconnectApp } from './api'

/** Of the address that the answer went to, or the scheme of an app. */
function hostOf({ redirect_uri }: ConnectedApp): string {
  const url = URL.canParse(redirect_uri) ? new URL(redirect_uri) : null
  if (!url) return redirect_uri
  return /^https?:$/.test(url.protocol) ? url.host : url.protocol
}

function limitOf({ scoped_teams, scoped_organizations }: ConnectedApp): string {
  if (scoped_teams) return scoped_teams.length === 1 ? '1 project' : `${scoped_teams.length} projects`
  return scoped_organizations ? 'One organisation' : 'All projects'
}

export function ConnectedAppsPage() {
  const queryClient = useQueryClient()
  const apps = useQuery(appsQuery)
  const [leaving, setLeaving] = useState<ConnectedApp | null>(null)
  const disconnect = useMutation({
    mutationFn: disconnectApp,
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: appsQuery.queryKey })
      setLeaving(null)
      toast.success('App disconnected')
    },
  })
  const columns: Column<ConnectedApp>[] = [
    {
      id: 'name',
      header: 'App',
      cell: (app) => (
        <span className="flex flex-col">
          <span className="font-medium break-words">{app.name}</span>
          <span className="text-xs break-all text-muted">{hostOf(app)}</span>
        </span>
      ),
      sortValue: (app) => app.name,
    },
    {
      id: 'access',
      header: 'Access',
      belowOnPhone: true,
      cell: (app) => (
        <span className="line-clamp-2 min-w-40" title={describeAccess(app.scopes)}>
          {describeAccess(app.scopes)}
        </span>
      ),
    },
    { id: 'where', header: 'Where', belowOnPhone: true, cell: limitOf },
    {
      id: 'used',
      header: 'Last used',
      belowOnPhone: true,
      cell: (app) => <TimeAgo value={app.last_used_at} />,
      sortValue: (app) => app.last_used_at,
    },
    {
      id: 'created',
      header: 'Connected',
      belowOnPhone: true,
      cell: (app) => <TimeAgo value={app.created_at} />,
      sortValue: (app) => app.created_at,
    },
    {
      id: 'actions',
      header: '',
      cell: (app) => (
        <IconButton label={`Revoke ${app.name}`} onClick={() => setLeaving(app)}>
          <Unplug size={14} aria-hidden />
        </IconButton>
      ),
    },
  ]
  return (
    <>
      <PageHeader title="Connected apps" description="Assistants and other apps that you let in by signing in." />
      <div className="flex flex-col gap-5">
        <Panel title="Your apps" flush>
          <DataTable
            label="Connected apps"
            columns={columns}
            rows={apps.data}
            rowKey={(app) => app.id}
            error={apps.error}
            onRetry={() => void apps.refetch()}
            empty={
              <EmptyState icon={<Plug size={20} aria-hidden />} title="No apps yet">
                Add the address below to an assistant. It then asks you here what it may do.
              </EmptyState>
            }
          />
        </Panel>
        <Panel title="Connect an assistant" description="Claude, Claude Code, Cursor, Codex and ChatGPT need only this address.">
          <CopyField value={`${window.location.origin}/mcp`} label="address" />
        </Panel>
      </div>
      <ConfirmDialog
        open={leaving !== null}
        onOpenChange={(open) => !open && setLeaving(null)}
        title={`Disconnect ${leaving?.name ?? 'app'}?`}
        confirmLabel="Revoke access"
        onConfirm={() => leaving && disconnect.mutate(leaving.id)}
        pending={disconnect.isPending}
        error={disconnect.error}
      >
        It loses access at once. To use it again, connect it again.
      </ConfirmDialog>
    </>
  )
}
