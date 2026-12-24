import { useQueries, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import type { PropertyFilter } from '@/components/property-filter'
import { RadioGroup } from '@/components/radio-group'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { type Issue, type RuleFilters, rulesQuery, saveRule, testRule } from './api'

type Scope = 'exact' | 'similar'

/** An id, a hash, or a number: what differs in messages about the same thing. The server reads the same with Rust and ClickHouse. */
const PARTS =
  /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b|\b0x[0-9a-f]+\b|\b(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{16,}\b|\b\d+(?:\.\d+)*/gi
const ID = '[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}'
const HEX = '(?:0[xX])?[0-9a-fA-F]+'
const NUMBER = '[0-9]+(?:\\.[0-9]+)*'

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/** A pattern for all messages that differ only in ids, hashes and numbers. Null if this one has none. */
export function messagePattern(message: string): { regex: string; shown: string } | null {
  let regex = ''
  let shown = ''
  let last = 0
  for (const match of message.matchAll(PARTS)) {
    const [part] = match
    const before = message.slice(last, match.index)
    regex += escaped(before) + (part.length === 36 && part.includes('-') ? ID : /^[\d.]+$/.test(part) ? NUMBER : HEX)
    shown += `${before}…`
    last = match.index + part.length
  }
  if (last === 0) return null
  const rest = message.slice(last)
  return { regex: `^${regex}${escaped(rest)}$`, shown: shown + rest }
}

/** What a rule for this issue looks for. */
export function similarFilters({ name, description }: Pick<Issue, 'name' | 'description'>, scope: Scope): RuleFilters | null {
  const pattern = scope === 'similar' ? messagePattern(description) : null
  if (scope === 'similar' && !pattern) return null
  const type: PropertyFilter = { type: 'event', key: '$exception_types', operator: 'exact', value: [name] }
  const value: PropertyFilter = pattern
    ? { type: 'event', key: '$exception_values', operator: 'regex', value: pattern.regex }
    : { type: 'event', key: '$exception_values', operator: 'exact', value: [description] }
  return { type: 'AND', values: [type, value] }
}

interface SuppressDialogProps {
  /** With the type and message of an exception, as people can rename an issue. */
  issue: Pick<Issue, 'id' | 'name' | 'description'>
  open: boolean
  onClose: () => void
}

/** After an issue is suppressed: others with the same message can be dropped as well, before they become issues. */
export function SuppressDialog({ issue, open, onClose }: SuppressDialogProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const pattern = messagePattern(issue.description)
  const [scope, setScope] = useState<Scope>('exact')
  const choices: Scope[] = pattern ? ['exact', 'similar'] : ['exact']
  const impacts = useQueries({
    queries: choices.map((one) => ({
      queryKey: ['errors', team.id, 'impact', issue.id, one],
      queryFn: () => testRule(team.id, 'suppression_rules', similarFilters(issue, one)!, '-7d'),
      enabled: open,
    })),
  })
  const impactOf = (one: Scope) => {
    const impact = impacts[choices.indexOf(one)]?.data
    return impact && `${plural(impact.exceptions, 'exception')} in ${plural(impact.issues, 'issue')} in the last 7 days`
  }
  const create = useMutation({
    mutationFn: () =>
      saveRule(team.id, 'suppression_rules', null, {
        filters: similarFilters(issue, scope)!,
        description: `Like the issue ${issue.name}`.slice(0, 1000),
        sampling_rate: 1,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: rulesQuery(team.id, 'suppression_rules').queryKey })
      toast.success('Rule created', 'You find it in the configuration of error tracking.')
      onClose()
    },
  })
  const hint = (one: Scope, message: string) => (
    <>
      <span className="font-mono wrap-anywhere">
        {issue.name}: {message}
      </span>
      {impactOf(one) && <span className="block">{impactOf(one)}</span>}
    </>
  )
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title="Suppress future exceptions?"
      description="A rule drops exceptions like this one before they are stored, also those that would become other issues. They cannot be brought back."
    >
      <div className="flex flex-col gap-4">
        <RadioGroup
          label="Which exceptions"
          name="scope"
          value={scope}
          onChange={setScope}
          options={[
            { value: 'exact', label: 'Only this message', hint: hint('exact', issue.description) },
            ...(pattern ? [{ value: 'similar' as const, label: 'Similar messages', hint: hint('similar', pattern.shown) }] : []),
          ]}
        />
        {create.error && <Banner tone="danger">{create.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose}>Not now</Button>
          <Button variant="primary" loading={create.isPending} onClick={() => create.mutate()}>
            Create rule
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
