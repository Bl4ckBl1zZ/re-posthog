import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryNode } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'

import { createInsight, type Insight } from './api'

/** Whether a query points at things that only its own project has, by their numbers. */
export const pointsAtOwnThings = (query: unknown): boolean =>
  /"kind":"ActionsNode"|"type":"(actions|cohort|static-cohort|precalculated-cohort|dynamic-cohort)"|"breakdown_type":"cohort"/.test(JSON.stringify(query) ?? '')

interface CopyToProjectProps {
  insight: Pick<Insight, 'name' | 'description' | 'tags'> & { query: QueryNode }
  onClose: () => void
}

/** Puts a copy of an insight into another project of the organisation. */
export function CopyToProject({ insight, onClose }: CopyToProjectProps) {
  const { organization, team } = useCurrentProject()
  const others = organization.teams.filter(({ id }) => id !== team.id)
  const [target, setTarget] = useState(String(others[0]?.id ?? ''))
  const copy = useMutation({
    mutationFn: () => createInsight(Number(target), insight),
  })
  const made = copy.data
  const name = others.find(({ id }) => String(id) === target)?.name ?? 'the other project'
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} size="sm" title="Copy to another project">
      {made ? (
        <>
          <p>
            The copy is in {name}.{' '}
            <AppLink href={`/project/${target}/insights/${made.short_id}`} className="text-accent hover:underline">
              Open it
            </AppLink>
          </p>
          <DialogActions>
            <Button onClick={onClose}>Close</Button>
          </DialogActions>
        </>
      ) : others.length === 0 ? (
        <>
          <p className="text-muted">Your organisation has no other project.</p>
          <DialogActions>
            <Button onClick={onClose}>Close</Button>
          </DialogActions>
        </>
      ) : (
        <Form error={copy.error} onSubmit={() => copy.mutate()}>
          <Field label="Project">
            <Select options={others.map((other) => ({ value: String(other.id), label: other.name }))} value={target} onChange={setTarget} />
          </Field>
          {pointsAtOwnThings(insight.query) && (
            <Banner tone="warning">It uses actions or cohorts, which the other project does not have. Choose others in the copy.</Banner>
          )}
          <DialogActions>
            <Button onClick={onClose}>Cancel</Button>
            <Button type="submit" variant="primary" loading={copy.isPending}>
              Copy
            </Button>
          </DialogActions>
        </Form>
      )}
    </Dialog>
  )
}
