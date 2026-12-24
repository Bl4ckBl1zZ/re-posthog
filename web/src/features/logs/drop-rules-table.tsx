import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { GripVertical, Plus, RefreshCw } from 'lucide-react'
import { type KeyboardEvent, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { changeRule, orderRules, type SamplingRule, samplingRulesQuery } from './api'
import { moved } from './columns'
import { describeRule, typeOf } from './drop-rules'

const CELL = 'border-b border-line px-3 py-2 align-middle'
const HEAD = 'h-8 border-b border-line px-3 text-left text-xs font-medium whitespace-nowrap text-muted'

/** The rules of logs and those of spans. The first that fits decides, so their order can be dragged. */
export function DropRules() {
  const { team, isProjectAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const logs = useQuery(samplingRulesQuery(team.id, 'logs'))
  const spans = useQuery(samplingRulesQuery(team.id, 'spans'))
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['logs', team.id, 'rules'] })
  return (
    <Panel
      id="drop-rules"
      flush
      title="Drop rules"
      description="What a rule leaves out is not stored and cannot be brought back. The rules are tried from the top, and the first one that fits decides."
      actions={
        <span className="flex gap-2">
          <Button icon={<RefreshCw size={14} aria-hidden />} loading={logs.isFetching} onClick={() => void refresh()}>
            Refresh list
          </Button>
          {isProjectAdmin && (
            <LinkButton to="/project/$teamId/logs/drop-rules/$ruleId" params={{ teamId: team.id, ruleId: 'new' }} icon={<Plus size={14} aria-hidden />}>
              New drop rule
            </LinkButton>
          )}
        </span>
      }
    >
      {logs.error ? (
        <ErrorState error={logs.error} onRetry={() => void logs.refetch()} />
      ) : !logs.data ? (
        <LoadingState />
      ) : logs.data.results.length === 0 ? (
        <EmptyState title="No drop rules">Everything that arrives is stored.</EmptyState>
      ) : (
        <Rules label="Drop rules" source="logs" rules={logs.data.results} />
      )}
      {spans.data && spans.data.results.length > 0 && (
        <>
          <h3 className="px-4 pt-4 pb-2 font-semibold">For traces</h3>
          <Rules label="Drop rules for traces" source="spans" rules={spans.data.results} />
        </>
      )}
    </Panel>
  )
}

function Rules({ label, source, rules }: { label: string; source: SamplingRule['source']; rules: SamplingRule[] }) {
  const { team, isProjectAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const { queryKey } = samplingRulesQuery(team.id, source)
  // The row that is dragged, and where it would go.
  const [drag, setDrag] = useState<{ from: number; to: number } | null>(null)
  const order = useMutation({
    mutationFn: (ids: string[]) => orderRules(team.id, source, ids),
    onMutate: (ids) => {
      const before = queryClient.getQueryData(queryKey)
      queryClient.setQueryData(queryKey, (page) => page && { ...page, results: ids.flatMap((id) => page.results.filter((rule) => rule.id === id)) })
      return { before }
    },
    onError: (error, _ids, context) => {
      queryClient.setQueryData(queryKey, context?.before)
      toast.error('The order was not saved', error.message)
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey }),
  })
  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => changeRule(team.id, id, { enabled }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey }),
    onError: (error) => void toast.error(error.message),
  })
  const move = (from: number, to: number) => {
    if (to === from || to < 0 || to >= rules.length) return
    order.mutate(moved(rules, from, to - from).map(({ id }) => id))
  }
  const onKeyDown = (event: KeyboardEvent, index: number) => {
    const by = event.key === 'ArrowUp' ? -1 : event.key === 'ArrowDown' ? 1 : 0
    if (by === 0) return
    event.preventDefault()
    move(index, index + by)
  }
  return (
    <div className="overflow-x-auto">
      <table aria-label={label} className="w-full border-separate border-spacing-0">
        <thead>
          <tr>
            {isProjectAdmin && (
              <th scope="col" className={HEAD}>
                <span className="sr-only">Move</span>
              </th>
            )}
            <th scope="col" className={HEAD}>
              Order
            </th>
            <th scope="col" className={HEAD}>
              Name
            </th>
            <th scope="col" className={HEAD}>
              Type
            </th>
            <th scope="col" className={cx(HEAD, 'text-right')}>
              Impact (24h)
            </th>
            <th scope="col" className={HEAD}>
              Enabled
            </th>
          </tr>
        </thead>
        <tbody>
          {rules.map((rule, index) => (
            <tr
              key={rule.id}
              onDragOver={(event) => {
                if (drag === null) return
                event.preventDefault()
                if (drag.to !== index) setDrag({ ...drag, to: index })
              }}
              onDrop={(event) => {
                event.preventDefault()
                if (drag) move(drag.from, index)
                setDrag(null)
              }}
              className={cx(drag?.from === index && 'opacity-50', drag && drag.to === index && drag.from !== index && 'bg-accent-soft')}
            >
              {isProjectAdmin && (
                <td className={cx(CELL, 'w-8')}>
                  <button
                    type="button"
                    draggable
                    aria-label={`Move ${rule.name}. Use the arrow keys.`}
                    onKeyDown={(event) => onKeyDown(event, index)}
                    onDragStart={(event) => {
                      event.dataTransfer.effectAllowed = 'move'
                      event.dataTransfer.setData('text/plain', rule.id)
                      setDrag({ from: index, to: index })
                    }}
                    onDragEnd={() => setDrag(null)}
                    className="flex size-6 cursor-grab items-center justify-center rounded-sm text-muted hover:bg-sunken"
                  >
                    <GripVertical size={14} aria-hidden />
                  </button>
                </td>
              )}
              <td className={cx(CELL, 'w-16 text-muted tabular-nums')}>{index + 1}</td>
              <td className={CELL}>
                <Link
                  to="/project/$teamId/logs/drop-rules/$ruleId"
                  params={{ teamId: team.id, ruleId: rule.id }}
                  className="font-medium text-accent wrap-anywhere hover:underline"
                >
                  {rule.name}
                </Link>
                <span className="block text-xs text-muted wrap-anywhere">{describeRule(rule)}</span>
              </td>
              <td className={cx(CELL, 'whitespace-nowrap')}>{typeOf(rule)}</td>
              <td className={cx(CELL, 'text-right whitespace-nowrap tabular-nums')}>
                {rule.dropped_24h === 0 ? <span className="text-muted">Nothing yet</span> : `${formatNumber(rule.dropped_24h)} dropped`}
              </td>
              <td className={cx(CELL, 'w-20')}>
                <button
                  type="button"
                  role="switch"
                  aria-checked={rule.enabled}
                  aria-label={`${rule.name} is on`}
                  disabled={!isProjectAdmin || toggle.isPending}
                  onClick={() => toggle.mutate({ id: rule.id, enabled: !rule.enabled })}
                  className={cx('flex h-4.5 w-8 items-center rounded-full p-0.5 disabled:opacity-50', rule.enabled ? 'justify-end bg-accent' : 'bg-muted')}
                >
                  <span aria-hidden className="size-3.5 rounded-full bg-surface" />
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
