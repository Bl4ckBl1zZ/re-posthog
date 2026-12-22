import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { PageHeader, Panel } from '@/components/page'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { meQuery } from '@/features/auth/api'

import { environmentQuery, resetToken } from './api'
import { snippets } from './snippets'

export function InstallPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  const [sdk, setSdk] = useState('html')
  // Looks for the first event while this page is open.
  const { data: me } = useQuery({ ...meQuery, refetchInterval: team.ingested_event === false ? 5000 : false })
  const receiving = me?.organization?.teams.find(({ id }) => id === team.id)?.ingested_event ?? team.ingested_event
  const host = window.location.origin
  return (
    <>
      <PageHeader
        title="Install and token"
        description="Send events from your app to this server with any PostHog SDK."
        actions={
          <>
            {receiving !== undefined && (
              <span role="status">
                {receiving ? <Badge tone="success">Receiving events</Badge> : <Badge>Waiting for the first event</Badge>}
              </span>
            )}
            <LinkButton to="/project/$teamId/activity/live" params={{ teamId: team.id }}>
              See live events
            </LinkButton>
          </>
        }
      />
      <div className="flex flex-col gap-5">
        <Panel title="Add it to your app">
          <Tabs
            label="SDK"
            value={sdk}
            onChange={setSdk}
            tabs={snippets(host, team.api_token).map(({ id, label, steps }) => ({
              value: id,
              label,
              content: (
                <ol className="flex flex-col gap-4">
                  {steps.map(({ title, code }) => (
                    <li key={title}>
                      <h3 className="mb-1.5 font-medium">{title}</h3>
                      <CodeBlock code={code} label={title} />
                    </li>
                  ))}
                </ol>
              ),
            }))}
          />
        </Panel>
        <Panel title="Project token" description="Any other SDK needs these two values. The token can be public: it only lets apps send events and read flags.">
          <dl className="grid max-w-xl gap-x-4 gap-y-3 sm:grid-cols-[6rem_1fr] sm:items-center">
            <dt className="font-medium">Host</dt>
            <dd className="min-w-0">
              <CopyField value={host} label="host" />
            </dd>
            <dt className="font-medium">Token</dt>
            <dd className="min-w-0">
              <CopyField value={team.api_token} label="token" />
            </dd>
          </dl>
          {isProjectAdmin && <ReplaceToken />}
        </Panel>
      </div>
    </>
  )
}

function ReplaceToken() {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)
  const replace = useMutation({
    mutationFn: () => resetToken(team.id),
    onSuccess: async (next) => {
      queryClient.setQueryData(environmentQuery(team.id).queryKey, next)
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      setOpen(false)
      toast.success('The project has a new token')
    },
  })
  return (
    <div className="mt-4">
      <Button onClick={() => setOpen(true)}>Replace token</Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title="Replace the project token?"
        confirmLabel="Replace token"
        onConfirm={() => replace.mutate()}
        pending={replace.isPending}
        error={replace.error}
      >
        Every app that uses the old token stops sending events until you update it. Those events are lost.
      </ConfirmDialog>
    </div>
  )
}
