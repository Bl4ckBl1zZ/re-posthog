import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Field, Input } from '@/components/field'
import { toast } from '@/components/toast'
import type { FeatureFlag } from '@/features/flags/api'
import { AskDialog } from '@/features/flags/ask-dialog'
import { useOtherProjects } from '@/features/flags/bulk'

import { actOn, type Experiment, keys } from './api'
import { FlagKeyField } from './flag-key'
import { toKey } from './status'

interface CopyDialogProps {
  experiment: Experiment
  /** Into another project, not this one. */
  elsewhere: boolean
  onClose: () => void
}

/** Makes a draft with the same variants, metrics and settings. */
export function CopyDialog({ experiment, elsewhere, onClose }: CopyDialogProps) {
  const { team } = useCurrentProject()
  const { others, nameOf } = useOtherProjects()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [target, setTarget] = useState<number | null>(elsewhere ? (others.length === 1 ? Number(others[0]?.value) : null) : team.id)
  const [typed, setTyped] = useState('')
  const [ownKey, setOwnKey] = useState<string | null>(null)
  const [flag, setFlag] = useState<FeatureFlag | null>(null)
  const name = typed.trim() === '' ? `${experiment.name} (Copy)` : typed.trim()
  const key = ownKey ?? toKey(name)
  const copy = useMutation({
    mutationFn: () => {
      const body = { name, feature_flag_key: flag?.key ?? key }
      return actOn(
        team.id,
        experiment.id,
        elsewhere ? { action: 'copy_to_project', body: { ...body, target_team_id: target ?? 0 } } : { action: 'duplicate', body },
      )
    },
    onSuccess: async ({ id }) => {
      onClose()
      await client.invalidateQueries({ queryKey: keys.all(target ?? team.id) })
      await client.invalidateQueries({ queryKey: ['flags', target ?? team.id] })
      toast.success(elsewhere ? `Copied to ${nameOf(target ?? 0)}` : 'Experiment duplicated')
      await navigate({
        to: '/project/$teamId/experiments/$experimentId',
        params: { teamId: target ?? team.id, experimentId: String(id) },
        search: {},
      })
    },
  })
  return (
    <AskDialog
      open
      onClose={() => !copy.isPending && onClose()}
      title={elsewhere ? 'Copy experiment to project' : 'Duplicate experiment'}
      error={copy.error}
      actions={
        <>
          <Button disabled={copy.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            loading={copy.isPending}
            disabledReason={target === null ? 'Select a project' : flag === null && key === '' ? 'Enter a feature flag key' : undefined}
            onClick={() => copy.mutate()}
          >
            {elsewhere ? 'Copy' : 'Duplicate'}
          </Button>
        </>
      }
    >
      <p>
        {elsewhere ? (
          'The experiment and its feature flag are copied as a draft. A new flag starts disabled. If you use a flag that is there already, its release conditions stay as they are.'
        ) : (
          <>
            Create a new experiment using the configuration from <strong>{experiment.name}</strong>.
          </>
        )}
      </p>
      {elsewhere && experiment.saved_metrics.length > 0 && (
        <Banner tone="warning">Shared metrics belong to one project, so the copy starts without them.</Banner>
      )}
      {elsewhere && (
        <Field label="Destination project">
          <Combobox
            aria-label="Destination project"
            placeholder="Select a project"
            options={others}
            value={target === null ? null : String(target)}
            onChange={(next) => {
              setTarget(Number(next))
              setOwnKey(null)
              setFlag(null)
            }}
          />
        </Field>
      )}
      {target !== null && (
        <>
          <Field label="Experiment name">
            <Input value={typed} placeholder={`${experiment.name} (Copy)`} onValueChange={setTyped} />
          </Field>
          <FlagKeyField key={target} teamId={target} value={key} onChange={setOwnKey} flag={flag} onFlag={setFlag} />
          {!elsewhere && flag === null && key !== experiment.feature_flag_key && (
            <p className="text-xs text-muted">
              Want both experiments on one flag?{' '}
              <button type="button" className="rounded-sm text-accent hover:underline" onClick={() => setOwnKey(experiment.feature_flag_key)}>
                Reuse {experiment.feature_flag_key}
              </button>
            </p>
          )}
        </>
      )}
    </AskDialog>
  )
}
