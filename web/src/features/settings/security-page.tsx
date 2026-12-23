import { useIsMutating, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, Skeleton } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { meQuery } from '@/features/auth/api'
import { plural } from '@/lib/format'

import {
  createBackupCodes,
  disableTwoFactor,
  endOtherSessions,
  endSession,
  type LoginSession,
  sessionsQuery,
  twoFactorQuery,
} from './api'
import { describeDevice } from './device'
import { BackupCodes, ConfirmPassword, TWO_FACTOR, TwoFactorSetup } from './two-factor-setup'

export function SecurityPage() {
  return (
    <>
      <PageHeader title="Sign-in and sessions" />
      <div className="flex flex-col gap-5">
        <TwoFactorPanel />
        <SessionsPanel />
      </div>
    </>
  )
}

function TwoFactorPanel() {
  const { organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const status = useQuery(twoFactorQuery)
  const [open, setOpen] = useState<'setup' | 'disable' | 'codes' | null>(null)
  const refresh = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: twoFactorQuery.queryKey }),
      queryClient.invalidateQueries({ queryKey: meQuery.queryKey }),
    ])
    setOpen(null)
  }
  // Codes that the server has made already must not get lost.
  const isBusy = useIsMutating({ mutationKey: TWO_FACTOR }) > 0
  const disable = useMutation({
    mutationKey: TWO_FACTOR,
    mutationFn: disableTwoFactor,
    onSuccess: async () => {
      await refresh()
      toast.success('Second factor turned off')
    },
  })
  const renew = useMutation({
    mutationKey: TWO_FACTOR,
    mutationFn: createBackupCodes,
    gcTime: 0,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: twoFactorQuery.queryKey }),
  })
  return (
    <Panel
      title="Second factor"
      description="Asks for a code from your phone when you sign in, so a stolen password is not enough."
      actions={
        status.data && (
          <Badge {...(status.data.is_enabled && { tone: 'success' })}>{status.data.is_enabled ? 'On' : 'Off'}</Badge>
        )
      }
    >
      {status.isPending && <Skeleton className="h-8 w-40" />}
      {status.isError && <ErrorState error={status.error} onRetry={() => void status.refetch()} />}
      {status.data && !status.data.is_enabled && (
        <Button variant="primary" onClick={() => setOpen('setup')}>
          Set up second factor
        </Button>
      )}
      {status.data?.is_enabled && (
        <div className="flex flex-col gap-3">
          <p>{plural(status.data.backup_codes_remaining, 'backup code')} left.</p>
          <div className="flex flex-wrap gap-2">
            <Button
              onClick={() => {
                renew.reset()
                setOpen('codes')
              }}
            >
              Make new backup codes
            </Button>
            {!organization.enforce_2fa && (
              <Button
                variant="danger"
                onClick={() => {
                  disable.reset()
                  setOpen('disable')
                }}
              >
                Turn off
              </Button>
            )}
          </div>
          {organization.enforce_2fa && (
            <p className="text-muted">{organization.name} requires a second factor, so it cannot be turned off.</p>
          )}
        </div>
      )}

      <Dialog
        open={open === 'setup'}
        // The factor may be on already when someone closes this at the backup codes.
        onOpenChange={(next) => !next && void refresh()}
        title="Set up second factor"
        sticky
        closable={!isBusy}
      >
        <TwoFactorSetup onDone={() => void refresh()} />
      </Dialog>
      <Dialog
        open={open === 'codes'}
        onOpenChange={(next) => !next && setOpen(null)}
        title="New backup codes"
        {...(!renew.data && { description: 'Your old codes stop working.' })}
        sticky
        closable={!isBusy}
      >
        {renew.data ? (
          <BackupCodes codes={renew.data.backup_codes} onDone={() => setOpen(null)} />
        ) : (
          <ConfirmPassword
            label="Make new codes"
            onConfirm={renew.mutate}
            pending={renew.isPending}
            error={renew.error}
          />
        )}
      </Dialog>
      <Dialog
        open={open === 'disable'}
        onOpenChange={(next) => !next && setOpen(null)}
        title="Turn off the second factor?"
        description="Your password alone is then enough to sign in. Your backup codes stop working."
      >
        <ConfirmPassword
          label="Turn off second factor"
          onConfirm={disable.mutate}
          pending={disable.isPending}
          error={disable.error}
        />
      </Dialog>
    </Panel>
  )
}

function SessionsPanel() {
  const queryClient = useQueryClient()
  const sessions = useQuery(sessionsQuery)
  const refresh = () => queryClient.invalidateQueries({ queryKey: sessionsQuery.queryKey })
  const end = useMutation({
    mutationFn: endSession,
    onSuccess: async () => {
      await refresh()
      toast.success('Signed out there')
    },
    onError: (error) => toast.error('Could not end the session', error.message),
  })
  const endOthers = useMutation({
    mutationFn: endOtherSessions,
    onSuccess: async () => {
      await refresh()
      toast.success('Signed out everywhere else')
    },
    onError: (error) => toast.error('Could not end the sessions', error.message),
  })
  const others = sessions.data?.some((session) => !session.is_current) ?? false
  const columns: Column<LoginSession>[] = [
    {
      id: 'device',
      header: 'Device',
      sortValue: (session) => describeDevice(session.user_agent),
      cell: (session) => (
        <span className="inline-flex items-center gap-1.5 font-medium whitespace-nowrap">
          {describeDevice(session.user_agent)}
          {session.is_current && <Badge tone="success">This one</Badge>}
        </span>
      ),
    },
    {
      id: 'activity',
      belowOnPhone: true,
      header: 'Last active',
      sortValue: (session) => session.last_seen_at,
      cell: (session) => <TimeAgo value={session.last_seen_at} />,
    },
    {
      id: 'created',
      belowOnPhone: true,
      header: 'Signed in',
      sortValue: (session) => session.created_at,
      cell: (session) => <TimeAgo value={session.created_at} />,
    },
    {
      id: 'end',
      header: 'Sign out',
      hideHeader: true,
      align: 'right',
      cell: (session) =>
        !session.is_current && (
          <Button
            size="sm"
            aria-label={`Sign out ${describeDevice(session.user_agent)}`}
            loading={end.isPending && end.variables === session.id}
            onClick={() => end.mutate(session.id)}
          >
            Sign out
          </Button>
        ),
    },
  ]
  return (
    <Panel
      title="Active sessions"
      description="Browsers that are signed in to your account."
      flush
      actions={
        others && (
          <Button onClick={() => endOthers.mutate()} loading={endOthers.isPending}>
            Sign out everywhere else
          </Button>
        )
      }
    >
      <DataTable
        label="Active sessions"
        columns={columns}
        rows={sessions.data}
        rowKey={(session) => session.id}
        error={sessions.error}
        onRetry={() => void sessions.refetch()}
        defaultSort={{ column: 'activity', descending: true }}
      />
    </Panel>
  )
}
