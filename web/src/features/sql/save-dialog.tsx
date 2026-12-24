import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useMemo, useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryAnswer } from '@/api/query'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { toast } from '@/components/toast'

import { createInsight, type Variable } from './api'
import { choose, type Rows } from './chart-data'
import { Grid } from './grid'
import { looksOf, toInsight } from './node'
import { drawnAs, SqlChart } from './sql-chart'
import { isUnnamed, type SqlTab } from './store'

/** The texts that can be saved: what is marked, or one of several statements. */
export interface Candidates {
  texts: string[]
  /** The one at the cursor. */
  at: number
  isSelection: boolean
}

interface SaveDialogProps {
  teamId: number
  timezone: string
  tab: SqlTab
  /** Id of the insight that it was opened from. */
  copyOf: number | undefined
  variables: readonly Variable[]
  candidates: Candidates
  /** The result that is on the page, and the text that gave it. */
  answer: QueryAnswer<unknown[][]> | undefined
  ran: string | undefined
  onClose: () => void
  /** With the text that was saved. */
  onSaved: (insight: { short_id: string; name: string }, sql: string) => void
}

const PREVIEW_ROWS = 20

export function SaveDialog({ teamId, timezone, tab, copyOf, variables, candidates, answer, ran, onClose, onSaved }: SaveDialogProps) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const [at, setAt] = useState(candidates.at)
  const { texts, isSelection } = candidates
  const sql = texts[at] ?? texts[0] ?? ''
  const { dashboard, draft } = tab
  const save = useMutation({
    mutationFn: ({ name }: { name: string }) =>
      createInsight(teamId, {
        name,
        description: '',
        query: toInsight({ ...draft, sql }, variables),
        ...(copyOf !== undefined && { copy_of: copyOf }),
        ...(dashboard !== undefined && { dashboards: [dashboard] }),
      }),
    onSuccess: async ({ short_id, name }) => {
      onSaved({ short_id, name }, sql)
      if (dashboard === undefined) {
        toast.success('Insight saved', `You're now viewing ${name}`)
        void navigate({ to: '/project/$teamId/insights/$shortId', params: { teamId, shortId: short_id } })
      } else {
        toast.success('Insight saved & added to dashboard')
        void client.invalidateQueries({ queryKey: ['dashboards', teamId] })
        void navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: dashboard } })
      }
      await client.invalidateQueries({ queryKey: ['insights', teamId] })
    },
  })
  const rows = useMemo((): Rows | null => (answer ? { columns: answer.columns ?? [], types: answer.types?.map(([, type]) => type) ?? [], rows: answer.results } : null), [answer])
  const looks = looksOf(draft)
  const drawn = rows && drawnAs(draft.display, rows)
  const label = isSelection ? 'Selection' : texts.length > 1 ? `Query ${at + 1} of ${texts.length}` : null
  return (
    <Dialog open onOpenChange={(isOpen) => !isOpen && onClose()} title="Save as new insight" size="lg">
      <Form<{ name: string }> error={save.error} onSubmit={({ name }) => save.mutate({ name: name.trim() })}>
        <TextField label="Name" name="name" required maxLength={400} placeholder="Please enter the new name" defaultValue={isUnnamed(tab.title) ? '' : tab.title} />
        {label && (
          <div className="flex items-center gap-1 text-xs text-muted">
            <span role="status" className="mr-auto">
              Saving: {label}
            </span>
            {texts.length > 1 && (
              <>
                <IconButton size="sm" label="Previous query" disabled={at === 0} icon={<ChevronLeft size={14} aria-hidden />} onClick={() => setAt(at - 1)} />
                <IconButton size="sm" label="Next query" disabled={at === texts.length - 1} icon={<ChevronRight size={14} aria-hidden />} onClick={() => setAt(at + 1)} />
              </>
            )}
          </div>
        )}
        <section aria-label="Preview" className="max-h-80 overflow-auto rounded-md border border-line">
          {rows && drawn && ran === sql && rows.rows.length > 0 ? (
            drawn === 'ActionsTable' ? (
              <Grid label="Preview" data={{ ...rows, rows: rows.rows.slice(0, PREVIEW_ROWS) }} look={looks.table} />
            ) : (
              <div className="p-3">
                <SqlChart data={rows} choice={choose(rows, draft.chart)} display={drawn} looks={looks} title="Preview" timezone={timezone} height={220} toolbar={false} />
              </div>
            )
          ) : (
            <>
              <pre className="p-3 font-mono text-xs whitespace-pre-wrap wrap-anywhere">{sql}</pre>
              <p className="border-t border-line px-3 py-2 text-xs text-muted">Run this query first to see its result here.</p>
            </>
          )}
        </section>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
