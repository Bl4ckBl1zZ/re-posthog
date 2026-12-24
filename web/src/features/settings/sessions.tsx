import { useQuery, useQueryClient } from '@tanstack/react-query'
import { LogOut } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { ValueIcon, WithIcon } from '@/components/value-icon'
import { formatDateTime } from '@/lib/format'

import { endOtherSessions, endSession, type LoginSession, sessionsQuery } from './api'
import { describeDevice, readDevice } from './device'

const METHODS: Record<string, string> = {
  password: 'Password',
  two_factor: 'Password and second factor',
  invite: 'Invite',
  signup: 'New account',
}

const none = <span className="text-muted">Unknown</span>

/** The logo of the browser, or that of the system if nobody knows the browser. */
function DeviceIcon({ userAgent }: { userAgent: string }) {
  const { browser, system } = readDevice(userAgent)
  return browser === undefined ? <ValueIcon kind="system" value={system} /> : <ValueIcon kind="browser" value={browser} />
}

/** `Berlin, Germany`: the country is at the end. */
const Place = ({ name }: { name: string }) => (
  <WithIcon kind="country" value={name.split(', ').at(-1)}>
    {name}
  </WithIcon>
)

/** Browsers that are signed in, and the way to sign them out. */
export function Sessions() {
  const queryClient = useQueryClient()
  const sessions = useQuery(sessionsQuery)
  const [asking, setAsking] = useState<LoginSession | 'others' | null>(null)
  const end = useMutation({
    mutationFn: (which: LoginSession | 'others') => (which === 'others' ? endOtherSessions() : endSession(which.id)),
    onSuccess: async (_, which) => {
      await queryClient.invalidateQueries({ queryKey: sessionsQuery.queryKey })
      setAsking(null)
      toast.success(which === 'others' ? 'Signed out everywhere else' : 'Signed out there')
    },
  })
  const ask = (which: LoginSession | 'others') => {
    end.reset()
    setAsking(which)
  }
  const hasOthers = sessions.data?.some((session) => !session.is_current) ?? false
  const columns: Column<LoginSession>[] = [
    {
      id: 'device',
      header: 'Device',
      sortValue: (session) => describeDevice(session.user_agent),
      cell: (session) => (
        <span className="inline-flex items-center gap-1.5 font-medium whitespace-nowrap">
          <DeviceIcon userAgent={session.user_agent} />
          {describeDevice(session.user_agent)}
          {session.is_current && <Badge tone="success">This device</Badge>}
        </span>
      ),
    },
    { id: 'place', belowOnPhone: true, header: 'Location', cell: ({ place }) => (place ? <Place name={place} /> : none) },
    {
      id: 'method',
      belowOnPhone: true,
      header: 'Signed in with',
      cell: ({ method }) => (method ? (METHODS[method] ?? method) : <span className="text-muted">–</span>),
    },
    {
      id: 'created',
      belowOnPhone: true,
      header: 'Started at',
      sortValue: (session) => session.created_at,
      cell: (session) => <span className="whitespace-nowrap">{formatDateTime(session.created_at)}</span>,
    },
    {
      id: 'activity',
      belowOnPhone: true,
      header: 'Last active',
      sortValue: (session) => session.last_seen_at,
      cell: (session) => <TimeAgo value={session.last_seen_at} />,
    },
    {
      id: 'end',
      header: 'Sign out',
      hideHeader: true,
      align: 'right',
      cell: (session) =>
        !session.is_current && (
          <IconButton
            size="sm"
            label={`Sign out ${describeDevice(session.user_agent)}`}
            icon={<LogOut size={14} aria-hidden />}
            onClick={() => ask(session)}
          />
        ),
    },
  ]
  return (
    <div className="flex flex-col items-start gap-4">
      <Button
        variant="danger"
        icon={<LogOut size={14} aria-hidden />}
        disabledReason={hasOthers ? undefined : 'There are no other devices to sign out'}
        onClick={() => ask('others')}
      >
        Sign out everywhere else
      </Button>
      <div className="w-full rounded-md border border-line bg-surface">
        <DataTable
          label="Web sessions"
          columns={columns}
          rows={sessions.data}
          rowKey={(session) => session.id}
          error={sessions.error}
          onRetry={() => void sessions.refetch()}
          defaultSort={{ column: 'activity', descending: true }}
          empty={<EmptyState title="No sessions found">Devices that are signed in to your account appear here.</EmptyState>}
        />
      </div>
      <ConfirmDialog
        open={asking !== null}
        onOpenChange={(open) => !open && setAsking(null)}
        title={asking === 'others' ? 'Sign out everywhere else?' : 'Sign out of this device?'}
        confirmLabel={asking === 'others' ? 'Sign out everywhere else' : 'Sign out'}
        onConfirm={() => asking && end.mutate(asking)}
        pending={end.isPending}
        error={end.error}
      >
        {asking === 'others'
          ? 'Every device except this one is signed out of your account at once.'
          : `${asking ? describeDevice(asking.user_agent) : 'This device'} is signed out of your account at once.`}
      </ConfirmDialog>
    </div>
  )
}
