import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'

import { changeSettings, type LogsSettings, settingsQuery } from './api'
import { SamplingRules } from './sampling-rules'

export function LogsSettingsPage() {
  const { team } = useCurrentProject()
  const settings = useQuery(settingsQuery(team.id))
  return (
    <>
      <PageHeader
        title="Settings for logs and traces"
        back={
          <Link to="/project/$teamId/logs" params={{ teamId: team.id }} className="hover:underline">
            Logs
          </Link>
        }
      />
      {settings.error ? (
        <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
      ) : settings.data ? (
        <div className="flex flex-col gap-4">
          <Settings key={team.id} saved={settings.data} />
          <SamplingRules key={`rules-${team.id}`} />
        </div>
      ) : (
        <LoadingState />
      )}
    </>
  )
}

interface Values {
  retention_days: string
  traces_retention_days: string
  daily_limit_mb: string
}

function Settings({ saved }: { saved: LogsSettings }) {
  const { team, isProjectAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const [persons, setPersons] = useState(saved.distinct_id_attribute_keys)
  const [sessions, setSessions] = useState(saved.session_id_attribute_keys)
  const save = useMutation({
    mutationFn: (values: Values) =>
      changeSettings(team.id, {
        retention_days: Number(values.retention_days),
        traces_retention_days: Number(values.traces_retention_days),
        daily_limit_mb: values.daily_limit_mb.trim() === '' ? null : Number(values.daily_limit_mb),
        distinct_id_attribute_keys: persons,
        session_id_attribute_keys: sessions,
      }),
    onSuccess: (settings) => {
      queryClient.setQueryData(settingsQuery(team.id).queryKey, settings)
      toast.success('Settings saved')
    },
  })
  const used = saved.used_today_bytes
  return (
    <Panel>
      {!isProjectAdmin && (
        <div className="mb-4">
          <Banner>Only admins of the project can change this.</Banner>
        </div>
      )}
      <Form<Values> onSubmit={save.mutate} error={save.error}>
        <TextField
          label="Keep logs for (days)"
          name="retention_days"
          type="number"
          min={1}
          max={3650}
          required
          disabled={!isProjectAdmin}
          defaultValue={String(saved.retention_days)}
          hint="For logs that arrive from now on. Those that are already here keep their date."
        />
        <TextField
          label="Keep traces for (days)"
          name="traces_retention_days"
          type="number"
          min={1}
          max={3650}
          required
          disabled={!isProjectAdmin}
          defaultValue={String(saved.traces_retention_days)}
        />
        <TextField
          label="Daily limit (MB)"
          name="daily_limit_mb"
          type="number"
          min={0}
          disabled={!isProjectAdmin}
          defaultValue={saved.daily_limit_mb === null ? '' : String(saved.daily_limit_mb)}
          hint={`Logs and traces over it are refused until midnight UTC. Leave it empty for no limit.${
            used === null ? '' : ` Today: ${(used / 2 ** 20).toFixed(1)} MB.`
          }`}
        />
        <Field label="Attributes with a person's distinct ID" hint="posthogDistinctId and similar names always work.">
          <MultiCombobox
            aria-label="Attributes with a person's distinct ID"
            options={[]}
            values={persons}
            onChange={setPersons}
            allowCustom
            disabled={!isProjectAdmin}
          />
        </Field>
        <Field label="Attributes with a session ID" hint="sessionId and similar names always work.">
          <MultiCombobox
            aria-label="Attributes with a session ID"
            options={[]}
            values={sessions}
            onChange={setSessions}
            allowCustom
            disabled={!isProjectAdmin}
          />
        </Field>
        {isProjectAdmin && (
          <div>
            <Button type="submit" variant="primary" loading={save.isPending}>
              Save
            </Button>
          </div>
        )}
      </Form>
    </Panel>
  )
}
