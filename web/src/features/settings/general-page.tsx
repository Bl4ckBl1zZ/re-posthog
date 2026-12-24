import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { meQuery } from '@/features/auth/api'

import { environmentQuery, resetToken } from './api'
import { Setting, SettingsPage } from './setting'
import { snippets } from './snippets'

export function GeneralPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  const host = window.location.origin
  return (
    <SettingsPage title="General">
      <Setting
        id="variables"
        description="What SDKs and scripts need to reach this project. Other tools often call the token your project API key."
      >
        <dl className="grid max-w-xl gap-x-4 gap-y-3 sm:grid-cols-[8rem_1fr] sm:items-center">
          <dt className="font-medium">Project token</dt>
          <dd className="min-w-0">
            <CopyField value={team.api_token} label="token" />
          </dd>
          <dt className="font-medium">Host</dt>
          <dd className="min-w-0">
            <CopyField value={host} label="host" />
          </dd>
          <dt className="font-medium">Project ID</dt>
          <dd className="min-w-0">
            <CopyField value={String(team.id)} label="project ID" />
          </dd>
        </dl>
        <p className="mt-2 max-w-xl text-xs text-muted">The token can be public: it only lets apps send events and read flags.</p>
        {isProjectAdmin && <ResetToken />}
      </Setting>
      <Setting id="snippet" description="Send events from your app to this server with any PostHog SDK.">
        <SdkSetup />
      </Setting>
    </SettingsPage>
  )
}

/** Whether events come in, and the code for each SDK. Also a step of the first tour, right below its title. */
export function SdkSetup({ heading: Heading = 'h3' }: { heading?: 'h2' | 'h3' }) {
  const { team } = useCurrentProject()
  const [sdk, setSdk] = useState('html')
  // Looks for the first event while this is open.
  const { data: environment } = useQuery({
    ...environmentQuery(team.id),
    refetchInterval: ({ state }) => (state.data?.ingested_event === false ? 5000 : false),
  })
  const receiving = environment?.ingested_event
  return (
    <div className="flex max-w-3xl flex-col gap-4">
      <div className="flex flex-wrap items-center gap-3">
        {receiving !== undefined && (
          <span role="status">
            {receiving ? <Badge tone="success">Receiving events</Badge> : <Badge>Waiting for the first event</Badge>}
          </span>
        )}
        <LinkButton size="sm" to="/project/$teamId/activity/live" params={{ teamId: team.id }}>
          See live events
        </LinkButton>
      </div>
      <Tabs
        label="SDK"
        value={sdk}
        onChange={setSdk}
        tabs={snippets(window.location.origin, team.api_token).map(({ id, label, steps }) => ({
          value: id,
          label,
          content: (
            <ol className="flex flex-col gap-4">
              {steps.map(({ title, code }) => (
                <li key={title}>
                  <Heading className="mb-1.5 font-medium">{title}</Heading>
                  <CodeBlock code={code} label={title} />
                </li>
              ))}
            </ol>
          ),
        }))}
      />
    </div>
  )
}

function ResetToken() {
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
      <Button
        variant="danger"
        onClick={() => {
          replace.reset()
          setOpen(true)
        }}
      >
        Reset project token
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title="Reset the project token?"
        confirmLabel="Reset"
        typeToConfirm="RESET"
        onConfirm={() => replace.mutate()}
        pending={replace.isPending}
        error={replace.error}
      >
        The old token stops working at once. Every app that uses it sends no events until you update it, and those events are lost.
        This cannot be undone.
      </ConfirmDialog>
    </div>
  )
}
