import { useQueryClient } from '@tanstack/react-query'
import { Boxes } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryNode } from '@/api/query'
import { Button, LinkButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'

import { type Cohort, createCohort } from './api'

interface SaveAsCohortProps {
  teamId: number
  /** An `ActorsQuery`, or SQL with a column `person_id` or `distinct_id`. */
  query: QueryNode
  /** Filters of a dashboard that the persons were found with. */
  filters?: Record<string, unknown> | undefined
  /** A name to start with. */
  name?: string
}

/** Keeps the persons that a query finds now as a static cohort. */
export function SaveAsCohort({ teamId, query, filters, name: suggested = '' }: SaveAsCohortProps) {
  const queryClient = useQueryClient()
  const [open, setOpen] = useState(false)
  const [name, setName] = useState(suggested)
  const [made, setMade] = useState<Cohort | null>(null)
  const save = useMutation({
    mutationFn: () => createCohort(teamId, { name, is_static: true, query, ...(filters && { filters_override: filters }) }),
    onSuccess: async (cohort) => {
      setMade(cohort)
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId, 'list'] })
    },
  })
  const show = () => {
    save.reset()
    setMade(null)
    setName(suggested)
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
        title={made ? 'Cohort saved' : 'Save as cohort'}
        description={
          made
            ? 'Its persons are added in the background. That can take a minute.'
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
            <TextField label="Name" name="name" required maxLength={400} value={name} onValueChange={setName} />
            <DialogActions>
              <Button onClick={() => setOpen(false)}>Cancel</Button>
              <Button type="submit" variant="primary" loading={save.isPending}>
                Save cohort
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
