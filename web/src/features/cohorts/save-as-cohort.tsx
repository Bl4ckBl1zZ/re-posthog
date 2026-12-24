import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Boxes } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryNode } from '@/api/query'
import { Button, LinkButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { RadioGroup } from '@/components/radio-group'

import { type Cohort, cohortsQuery, createCohort, updateCohort } from './api'

interface SaveAsCohortProps {
  teamId: number
  /** An `ActorsQuery`, or SQL with a column `person_id` or `distinct_id`. */
  query: QueryNode
  /** Filters of a dashboard that the persons were found with. */
  filters?: Record<string, unknown> | undefined
  /** A name to start with. */
  name?: string
}

/** Keeps the persons that a query finds now as a static cohort, or adds them to one. */
export function SaveAsCohort({ teamId, query, filters, name: suggested = '' }: SaveAsCohortProps) {
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)
  const [name, setName] = useState(suggested)
  const [target, setTarget] = useState<'new' | 'existing'>('new')
  const [chosen, setChosen] = useState<string | null>(null)
  const [made, setMade] = useState<Cohort | null>(null)
  const cohorts = useQuery({ ...cohortsQuery(teamId), enabled: open && target === 'existing' })
  const isNew = target === 'new'
  const save = useMutation({
    mutationFn: () => {
      const list = { query, ...(filters && { filters_override: filters }) }
      return isNew ? createCohort(teamId, { name, is_static: true, ...list }) : updateCohort(teamId, Number(chosen), list)
    },
    onSuccess: async (cohort) => {
      setMade(cohort)
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId] })
    },
  })
  const show = () => {
    save.reset()
    setMade(null)
    setName(suggested)
    setTarget('new')
    setChosen(null)
    setOpen(true)
  }
  return (
    <>
      <Button size="sm" icon={<Boxes size={14} aria-hidden />} onClick={show}>
        Save as cohort
      </Button>
      <Dialog
        open={open}
        onOpenChange={setOpen}
        size="sm"
        title={!made ? 'Save as cohort' : isNew ? 'Cohort saved' : 'Persons added'}
        description={
          made
            ? `${isNew ? 'Its' : 'The'} persons are added in the background. That can take a minute.`
            : `All persons that are found now, also those that are not in the list here. Later ones are not added.${
                filters ? ' The filters of the dashboard are used as they are now: changing them later does not change the cohort.' : ''
              }`
        }
      >
        {made ? (
          <DialogActions>
            <Button onClick={() => setOpen(false)}>Close</Button>
            <LinkButton
              variant="primary"
              to="/project/$teamId/cohorts/$cohortId"
              params={{ teamId, cohortId: String(made.id) }}
            >
              Open cohort
            </LinkButton>
          </DialogActions>
        ) : (
          <Form error={save.error} onSubmit={() => save.mutate()}>
            <RadioGroup
              label="Add the persons to"
              name="target"
              value={target}
              onChange={(next) => {
                save.reset()
                setTarget(next)
              }}
              options={[
                { value: 'new', label: 'A new cohort' },
                { value: 'existing', label: 'A cohort that exists already', hint: 'Only static ones. Who is in it stays in it.' },
              ]}
            />
            {isNew ? (
              <TextField label="Name" name="name" required maxLength={400} value={name} onValueChange={setName} />
            ) : (
              <Field label="Cohort" name="query">
                <Combobox
                  options={(cohorts.data?.results ?? []).filter((cohort) => cohort.is_static).map(({ id, name: label }) => ({ value: String(id), label }))}
                  value={chosen}
                  onChange={setChosen}
                  loading={cohorts.isPending}
                  placeholder="Choose a cohort"
                  searchPlaceholder="Search static cohorts"
                  empty={cohorts.error ? 'The cohorts could not be loaded.' : 'No static cohort with this name.'}
                />
              </Field>
            )}
            <DialogActions>
              <Button onClick={() => setOpen(false)}>Cancel</Button>
              <Button type="submit" variant="primary" disabled={!isNew && chosen === null} loading={save.isPending}>
                {isNew ? 'Save cohort' : 'Add to cohort'}
              </Button>
            </DialogActions>
          </Form>
        )}
      </Dialog>
    </>
  )
}

/** Whether the rows of a query say which person they are about. */
export const hasPersons = (columns: readonly string[]) => columns.includes('person_id') || columns.includes('distinct_id')
