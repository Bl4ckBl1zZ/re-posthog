import { linkOptions } from '@tanstack/react-router'
import { useState } from 'react'

import type { QueryAnswer, QueryRun } from '@/api/query'

import { Button, IconButton } from './button'
import { Panel } from './page'
import { QueryView } from './query-view'
import { SidePanel } from './side-panel'
import { DataTable } from './table'

interface Person {
  id: number
  name: string
  seen: string
}
const PERSONS = Array.from({ length: 12 }, (_, id): Person => ({ id, name: `Person ${id + 1}`, seen: `${id + 1} h ago` }))

const nothing = () => undefined
const idle: QueryRun<number[]> = {
  data: undefined,
  error: null,
  isRunning: false,
  waitsForLong: false,
  isOutdated: false,
  isCancelled: false,
  cancel: nothing,
  refresh: nothing,
}
const answer: QueryAnswer<number[]> = {
  results: [12, 19, 8],
  columns: null,
  types: null,
  hasMore: false,
  is_cached: true,
  last_refresh: new Date(Date.now() - 120_000).toISOString(),
  timezone: 'UTC',
}
const RUNS: [string, Partial<QueryRun<number[]>>][] = [
  ['Done', { data: answer }],
  ['Running', { isRunning: true }],
  ['Waiting for a long one', { isRunning: true, waitsForLong: true }],
  ['The next is running', { data: answer, isRunning: true, isOutdated: true }],
  ['Stopped', { isCancelled: true }],
  ['Failed', { error: new Error('The server had a problem.') }],
  ['Failed to refresh', { data: answer, error: new Error('The server had a problem.') }],
]

function Broken(): never {
  throw new Error('A fault in a component')
}

export default function Example() {
  const [open, setOpen] = useState<Person | null>(null)
  const [count, setCount] = useState(4)
  const [broken, setBroken] = useState(false)
  return (
    <>
      <Panel title="Rows that are links, page by page" flush>
        <DataTable
          label="Persons"
          columns={[
            { id: 'name', header: 'Name', cell: (row) => <span className="font-medium">{row.name}</span> },
            { id: 'seen', header: 'Last seen', belowOnPhone: true, cell: (row) => row.seen },
            {
              id: 'open',
              header: 'Details',
              hideHeader: true,
              align: 'right',
              cell: (row) => (
                <Button size="sm" onClick={() => setOpen(row)}>
                  Details of {row.name}
                </Button>
              ),
            },
          ]}
          rows={PERSONS.slice(0, count)}
          rowKey={(row) => row.id}
          selectedKey={open?.id ?? null}
          rowLink={(row) => linkOptions({ to: '/project/$teamId/persons', params: { teamId: row.id } })}
          more={{ hasMore: count < 12, isLoading: false, error: null, load: () => setCount(count + 4) }}
        />
      </Panel>
      <div className="grid gap-5 lg:grid-cols-2">
        {RUNS.map(([title, run]) => (
          <Panel key={title} title={title} flush>
            <QueryView run={{ ...idle, ...run }} minHeight="10rem">
              {({ results }) => <p className="p-4 text-xl">{results.join(', ')}</p>}
            </QueryView>
          </Panel>
        ))}
      </div>
      <Panel title="A fault" actions={<Button onClick={() => setBroken(true)}>Break this panel</Button>}>
        {broken ? <Broken /> : 'This works.'}
      </Panel>
      <SidePanel
        open={open !== null}
        onClose={() => setOpen(null)}
        title={open?.name ?? ''}
        description={`Last seen ${open?.seen}`}
        {...(open && { contentKey: open.id })}
        actions={<IconButton label="Edit" icon={<span aria-hidden>E</span>} />}
      >
        <p>Properties and events of {open?.name}.</p>
      </SidePanel>
    </>
  )
}
