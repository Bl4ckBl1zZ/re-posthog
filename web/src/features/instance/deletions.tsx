import { useQuery, useQueryClient } from '@tanstack/react-query'

import { useMutation } from '@/api/mutation'
import { Badge } from '@/components/badge'
import type { Tone } from '@/components/banner'
import { Button } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import { cancelDeletion, type Deletion, deletionsQuery } from './api'

const STATES: Record<Deletion['state'], { label: string; tone: Tone }> = {
  waiting: { label: 'Waiting', tone: 'warning' },
  running: { label: 'Deleting', tone: 'danger' },
  done: { label: 'Deleted', tone: 'info' },
  cancelled: { label: 'Cancelled', tone: 'success' },
}
const KINDS: Record<string, string> = { organization: 'Organisation', project: 'Project', team: 'Environment' }

/** What was deleted, and the way back while its data is still there. */
export function Deletions() {
  const queryClient = useQueryClient()
  const list = useQuery(deletionsQuery)
  const cancel = useMutation({
    mutationFn: cancelDeletion,
    onSuccess: ({ name }) => {
      toast.success(`${name} is back`)
      // It can be one of their own projects.
      void queryClient.invalidateQueries()
    },
    onError: (error) => void toast.error(error.message),
  })
  const columns: Column<Deletion>[] = [
    { id: 'name', header: 'Name', cell: ({ name }) => <span className="wrap-anywhere">{name}</span> },
    { id: 'kind', header: 'Kind', belowOnPhone: true, cell: ({ kind }) => KINDS[kind] ?? kind },
    {
      id: 'state',
      header: 'State',
      cell: ({ state }) => <Badge tone={STATES[state].tone}>{STATES[state].label}</Badge>,
    },
    {
      id: 'asked',
      header: 'Asked for',
      belowOnPhone: true,
      cell: ({ requested_at, requested_by }) => (
        <>
          <TimeAgo value={requested_at} />
          {requested_by != null && ` by user ${requested_by}`}
        </>
      ),
    },
    {
      id: 'time',
      header: 'Data goes',
      belowOnPhone: true,
      cell: ({ state, due_at, finished_at }) =>
        state === 'cancelled' ? 'Stays' : <TimeAgo value={state === 'done' ? (finished_at ?? due_at) : due_at} />,
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: ({ id, name, state }) =>
        state === 'waiting' && (
          <Button
            size="sm"
            aria-label={`Bring back ${name}`}
            loading={cancel.isPending && cancel.variables === id}
            onClick={() => cancel.mutate(id)}
          >
            Bring back
          </Button>
        ),
    },
  ]
  return (
    <Panel
      title="Deleted projects and organisations"
      description="Nobody can open them any more. Their data goes a day later, and until then they can be brought back."
      flush
    >
      <DataTable
        label="Deleted projects and organisations"
        columns={columns}
        rows={list.data}
        rowKey={({ id }) => id}
        error={list.error}
        onRetry={() => void list.refetch()}
        empty={<EmptyState title="None">Nothing was deleted.</EmptyState>}
      />
    </Panel>
  )
}
