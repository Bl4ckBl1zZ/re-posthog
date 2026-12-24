import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { Boxes } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Button, LinkButton } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { Divider, Section } from '@/features/definitions/section'
import { useShortcut } from '@/lib/shortcuts'

import { type CohortChange, createCohort } from './api'
import { type Groups, isReady, newCriterion } from './criteria'
import { CriteriaEditor } from './criteria-editor'
import { CsvField, csvProblem } from './csv-field'
import { type Chosen, PersonPicker } from './person-picker'

const route = getRouteApi('/signed-in/project/$teamId/cohorts/new')

const TYPES = [
  { value: 'static', label: 'Static · Updated manually' },
  { value: 'dynamic', label: 'Dynamic · Updates automatically' },
] as const
const SOURCES = [
  { value: 'criteria', label: 'Criteria · One-time snapshot' },
  { value: 'people', label: 'Upload or add people' },
] as const
type Source = (typeof SOURCES)[number]['value']

const HELP: Record<Source, string> = {
  criteria:
    'People matching the criteria below will be snapshotted into a fixed list when the cohort is created. Unlike a dynamic cohort, the list will not update as people change.',
  people: 'Manually add people via CSV upload or by selecting them individually.',
}

export function TestAccountsSwitch({ checked, onChange }: { checked: boolean; onChange: (checked: boolean) => void }) {
  return (
    <Switch
      label="Filter out internal and test users"
      hint="Only the filters about persons in your settings apply to cohorts."
      checked={checked}
      onChange={onChange}
    />
  )
}

export function NewCohortPage() {
  const teamId = useTeamId()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const { type = 'dynamic' } = route.useSearch()
  const isStatic = type === 'static'
  const [name, setName] = useState('')
  const [description, setDescription] = useState('')
  const [source, setSource] = useState<Source>('people')
  const [groups, setGroups] = useState<Groups>({ type: 'OR', values: [{ type: 'AND', values: [newCriterion()] }] })
  const [withoutTests, setWithoutTests] = useState(false)
  const [file, setFile] = useState<File | null>(null)
  const [chosen, setChosen] = useState<Chosen>(new Map())
  const create = useMutation({
    mutationFn: async ({ list, ...body }: CohortChange & { list: File | null }) =>
      createCohort(teamId, list ? { ...body, csv: await list.text() } : body),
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
  const byCriteria = !isStatic || source === 'criteria'
  const canSave = byCriteria ? isReady(groups) : tooLarge === undefined && (file !== null || chosen.size > 0)
  const save = () => {
    if (!canSave || create.isPending) return
    const filters = { properties: groups, ...(withoutTests && { filterTestAccounts: true }) }
    create.mutate({
      name,
      description,
      ...(isStatic && { is_static: true }),
      ...(byCriteria ? { filters } : chosen.size > 0 && { _create_static_person_ids: [...chosen.keys()] }),
      list: byCriteria ? null : file,
    })
  }
  useShortcut('mod+alt+s', 'Save', save)
  const isDirty = name !== '' || description !== '' || file !== null || chosen.size > 0
  return (
    <>
      <SceneHeader
        name="New cohort"
        canEdit={false}
        icon={<Boxes size={20} aria-hidden />}
        back={
          <BackLink to="/project/$teamId/cohorts" memoryKey="cohorts">
            Cohorts
          </BackLink>
        }
        actions={
          <>
            <LinkButton size="sm" to="/project/$teamId/cohorts" params={{ teamId }}>
              Cancel
            </LinkButton>
            <Button size="sm" variant="primary" loading={create.isPending} disabled={!canSave} onClick={save}>
              Save
            </Button>
          </>
        }
      />
      <Form error={create.error} onSubmit={save}>
        <div className="flex max-w-3xl flex-col gap-4">
          <TextField label="Name" name="name" required maxLength={400} value={name} onValueChange={setName} />
          <Field label="Description" name="description">
            <TextArea
              rows={2}
              placeholder="Enter description (optional)"
              value={description}
              onChange={(event) => setDescription(event.currentTarget.value)}
            />
          </Field>
        </div>
      </Form>
      <div className="mt-4 flex max-w-3xl flex-col gap-4">
        <div className="flex flex-col gap-1.5">
          <Select
            aria-label="Type"
            options={TYPES}
            value={type}
            onChange={(next) => void navigate({ search: { type: next === 'static' ? next : undefined }, replace: true })}
          />
          <p className="text-muted">
            Static cohorts are created once and never updated, while dynamic cohorts are recalculated based on the latest data.
          </p>
        </div>
        {isStatic && (
          <Section title="Populate from" description={HELP[source]}>
            <Select aria-label="Populate from" options={SOURCES} value={source} onChange={setSource} />
          </Section>
        )}
      </div>
      <Divider />
      {byCriteria ? (
        <CriteriaEditor
          teamId={teamId}
          groups={groups}
          onChange={setGroups}
          aside={<TestAccountsSwitch checked={withoutTests} onChange={setWithoutTests} />}
        />
      ) : (
        <div className="flex max-w-3xl flex-col gap-4">
          <Section title="Upload users">
            <CsvField onChange={setFile} error={tooLarge} />
          </Section>
          <div className="flex items-center gap-3 text-xs font-semibold text-muted">
            <span className="h-px flex-1 bg-line" />
            OR
            <span className="h-px flex-1 bg-line" />
          </div>
          <Section title="Add users manually" description="Select the users that you would like to add to the new cohort.">
            <PersonPicker chosen={chosen} onChange={setChosen} />
          </Section>
        </div>
      )}
      <UnsavedGuard when={isDirty && !create.isPending && !create.isSuccess} />
    </>
  )
}
