import { useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { RadioGroup } from '@/components/radio-group'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'

import { type CohortChange, createCohort } from './api'
import { type Groups, isReady, newCriterion } from './criteria'
import { CriteriaEditor } from './criteria-editor'
import { CsvField, csvProblem } from './csv-field'

const KINDS = [
  { value: 'dynamic', label: 'By criteria', hint: 'Persons come and go as they start and stop to match.' },
  { value: 'static', label: 'From a list', hint: 'The persons in a file. Only you add and remove them.' },
] as const

export function NewCohortPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { type = 'dynamic' } = useSearch({ from: '/signed-in/project/$teamId/cohorts/new' })
  const isStatic = type === 'static'
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [groups, setGroups] = useState<Groups>({ type: 'OR', values: [{ type: 'AND', values: [newCriterion()] }] })
  const [file, setFile] = useState<File | null>(null)
  const create = useMutation({
    mutationFn: async (body: CohortChange & { file?: File }) => {
      const { file: list, ...rest } = body
      return createCohort(teamId, list ? { ...rest, csv: await list.text() } : rest)
    },
    onSuccess: async (cohort) => {
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId, 'list'] })
      toast.success('Cohort saved')
      void navigate({
        to: '/project/$teamId/cohorts/$cohortId',
        params: { teamId, cohortId: String(cohort.id) },
        // The form is saved, but its guard does not know yet.
        ignoreBlocker: true,
      })
    },
  })
  const tooLarge = csvProblem(file)
  return (
    <>
      <PageHeader
        title="New cohort"
        back={
          <Link to="/project/$teamId/cohorts" params={{ teamId }} className="hover:underline">
            Cohorts
          </Link>
        }
      />
      <Form
        error={create.error}
        onSubmit={() =>
          create.mutate({
            name,
            description,
            ...(isStatic ? { is_static: true, ...(file && { file }) } : { filters: { properties: groups } }),
          })
        }
      >
        <Panel>
          <div className="flex max-w-xl flex-col gap-4">
            <TextField label="Name" name="name" required maxLength={400} value={name} onValueChange={setName} />
            <Field label="Description" name="description">
              <TextArea
                rows={2}
                value={description}
                onChange={(event) => setDescription(event.currentTarget.value)}
              />
            </Field>
            <RadioGroup
              label="Who is in it"
              name="kind"
              options={KINDS}
              value={type}
              onChange={(kind) =>
                void navigate({
                  to: '/project/$teamId/cohorts/new',
                  params: { teamId },
                  search: { type: kind === 'static' ? kind : undefined },
                  replace: true,
                })
              }
            />
            {isStatic && <CsvField onChange={setFile} error={tooLarge} required />}
          </div>
        </Panel>
        {!isStatic && (
          <Panel title="Criteria">
            <CriteriaEditor teamId={teamId} groups={groups} onChange={setGroups} />
          </Panel>
        )}
        <div>
          <Button
            type="submit"
            variant="primary"
            loading={create.isPending}
            disabled={isStatic ? tooLarge !== undefined : !isReady(groups)}
          >
            Create cohort
          </Button>
        </div>
      </Form>
      <UnsavedGuard when={name !== '' && !create.isPending && !create.isSuccess} />
    </>
  )
}
