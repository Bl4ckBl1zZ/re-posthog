import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Check, ListChecks, SkipForward, Undo2 } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { cx } from '@/lib/cx'

import { environmentQuery, type EnvironmentSettings } from './api'
import { chosenProducts, type ProductKey, PRODUCTS, savedTasks, stateOf, type TaskState, tasksOf } from './quick-start-tasks'
import { useEnvironmentSave } from './save'

/** What is left to do with a product, with links to the places. */
export function QuickStartList({ environment, product, onOpen }: { environment: EnvironmentSettings; product: ProductKey; onOpen?: () => void }) {
  const { team } = useCurrentProject()
  const { save, disabled } = useEnvironmentSave({ message: 'Quick start saved' })
  const mark = (id: string, state: TaskState | undefined) => {
    const { [id]: _before, ...rest } = savedTasks(environment)
    save.mutate({ settings: { onboarding_tasks: state === undefined ? rest : { ...rest, [id]: state } } })
  }
  return (
    <ul aria-label="Quick start" className="flex flex-col gap-1">
      {tasksOf(product).map((task) => {
        const state = stateOf(task, environment)
        // What the project shows by itself cannot be taken back here.
        const isFixed = task.isDone?.(environment) ?? false
        return (
          <li key={task.id} className="flex items-start gap-2 rounded-md px-2 py-1.5 hover:bg-sunken">
            <span
              aria-hidden
              className={cx(
                'mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full border',
                state === 'completed' ? 'border-success bg-success text-surface' : 'border-muted',
              )}
            >
              {state === 'completed' && <Check size={11} strokeWidth={3} />}
            </span>
            <Link
              to={task.to}
              params={{ teamId: team.id }}
              {...(task.hash !== undefined && { hash: task.hash })}
              onClick={() => {
                if (!task.isDone && state === undefined && !disabled) mark(task.id, 'completed')
                onOpen?.()
              }}
              className="min-w-0 flex-1"
            >
              <span className={cx('block font-medium', state !== undefined && 'text-muted line-through')}>{task.title}</span>
              <span className="sr-only">{state === 'completed' ? 'Done. ' : state === 'skipped' ? 'Skipped. ' : ''}</span>
              <span className="block text-xs text-muted">{task.description}</span>
            </Link>
            {!disabled &&
              !isFixed &&
              (state === undefined ? (
                <IconButton size="sm" label={`Skip ${task.title}`} icon={<SkipForward size={13} aria-hidden />} onClick={() => mark(task.id, 'skipped')} />
              ) : (
                <IconButton size="sm" label={`Take back ${task.title}`} icon={<Undo2 size={13} aria-hidden />} onClick={() => mark(task.id, undefined)} />
              ))}
          </li>
        )
      })}
    </ul>
  )
}

const leftOf = (environment: EnvironmentSettings, product: ProductKey) => tasksOf(product).filter((task) => stateOf(task, environment) === undefined).length

/** A button for the frame, with how much is left. Gone once everything that was chosen is done or skipped. */
export function QuickStartButton() {
  const { team } = useCurrentProject()
  const environment = useQuery(environmentQuery(team.id)).data
  const [open, setOpen] = useState(false)
  const [picked, setPicked] = useState<ProductKey | null>(null)
  if (!environment) return null
  const chosen = chosenProducts(environment)
  const left = chosen.reduce((sum, product) => sum + leftOf(environment, product), 0)
  if (left === 0 && !open) return null
  const product = picked ?? chosen.find((one) => leftOf(environment, one) > 0) ?? chosen[0] ?? 'product_analytics'
  const all = tasksOf(product).length
  return (
    <Popover
      label="Quick start"
      align="end"
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button size="sm" icon={<ListChecks size={14} aria-hidden />}>
          Quick start <Badge tone="info">{left}</Badge>
        </Button>
      }
    >
      <div className="flex w-88 max-w-full flex-col gap-2 p-3">
        <Select
          aria-label="Product"
          options={PRODUCTS.map(({ key, name }) => ({ value: key, label: name }))}
          value={product}
          onChange={setPicked}
        />
        <p className="text-xs text-muted">
          {all - leftOf(environment, product)} of {all} done
        </p>
        <QuickStartList environment={environment} product={product} onOpen={() => setOpen(false)} />
      </div>
    </Popover>
  )
}
