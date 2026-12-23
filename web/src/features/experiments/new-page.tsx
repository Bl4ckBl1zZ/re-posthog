import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { toast } from '@/components/toast'

import { createExperiment, keys, type NewExperiment, type Variant } from './api'
import { toKey } from './status'
import { VariantsEditor, variantsProblem } from './variants-editor'

interface Values {
  name: string
  description: string
  feature_flag_key: string
  rollout: string
}

export function NewExperimentPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [name, setName] = useState('')
  const [key, setKey] = useState<string | null>(null)
  const [variants, setVariants] = useState<Variant[]>([
    { key: 'control', rollout_percentage: 50 },
    { key: 'test', rollout_percentage: 50 },
  ])
  const [problem, setProblem] = useState<string | null>(null)
  const create = useMutation({
    mutationFn: (body: NewExperiment) => createExperiment(teamId, body),
    onSuccess: async ({ id }) => {
      await client.invalidateQueries({ queryKey: keys.all(teamId) })
      toast.success('Draft created')
      await navigate({
        to: '/project/$teamId/experiments/$experimentId',
        params: { teamId, experimentId: String(id) },
      })
    },
  })
  const params = { teamId }
  return (
    <div className="max-w-2xl">
      <PageHeader
        title="New experiment"
        description="This makes a draft. Metrics come next, and nobody sees a variant before you launch it."
        back={
          <Link to="/project/$teamId/experiments" params={params} className="hover:underline">
            Experiments
          </Link>
        }
      />
      <Panel>
        <Form<Values>
          error={problem === null ? create.error : new Error(problem)}
          onSubmit={({ description, rollout, ...values }) => {
            const found = variantsProblem(variants)
            setProblem(found)
            if (found !== null) return
            create.mutate({
              ...values,
              description,
              feature_flag: {
                filters: { multivariate: { variants }, groups: [{ rollout_percentage: Number(rollout) }] },
              },
            })
          }}
        >
          <TextField label="Name" name="name" required value={name} onValueChange={setName} />
          <Field label="Hypothesis" name="description" hint="What you change, and what you expect from it.">
            <TextArea rows={3} />
          </Field>
          <Field
            label="Key of the feature flag"
            name="feature_flag_key"
            hint="Your code asks for this flag. If one with this key exists, the experiment uses it with its own variants."
          >
            <Input mono required value={key ?? toKey(name)} onValueChange={setKey} />
          </Field>
          <VariantsEditor variants={variants} onChange={setVariants} />
          <TextField label="Share of people who take part, in percent" name="rollout" type="number" min={0} max={100} step="any" required defaultValue="100" />
          <DialogActions>
            <LinkButton to="/project/$teamId/experiments" params={params}>
              Cancel
            </LinkButton>
            <Button type="submit" variant="primary" loading={create.isPending}>
              Create draft
            </Button>
          </DialogActions>
        </Form>
      </Panel>
    </div>
  )
}
