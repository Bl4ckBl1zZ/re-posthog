import { act, screen, waitFor } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { QueryView } from '@/components/query-view'
import { fail } from '@/testing/mock'
import { answerQueries, queryAnswers } from '@/testing/query'
import { renderWithData } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { type QueryNode, type QueryRun, type QuerySpec, useQueryRun } from './query'

let run: QueryRun<string[]>
function Probe({ teamId = 1, spec }: { teamId?: number; spec: QuerySpec | null }) {
  run = useQueryRun<string[]>(teamId, spec)
  return <QueryView run={run} idle="Nothing asked">{({ results }) => <p>{results.join()}</p>}</QueryView>
}
const sql = (query: string): QuerySpec => ({ query: { kind: 'HogQLQuery', query } })
const bodies = (world: World, team = 1) => sent(world, 'POST', `/api/environments/${team}/query/`)

/** Answers each query with its own text, `slow` ones when they are let go. */
function setUp(spec: QuerySpec | null) {
  const app = renderWithData(<Probe spec={spec} />)
  const waiting: (() => void)[] = []
  const answer = async ({ query }: QueryNode, teamId: number) => {
    if (String(query).includes('slow')) await new Promise<void>((resolve) => waiting.push(resolve))
    if (String(query).includes('wrong')) throw fail(400, 'invalid_hogql', 'Unknown column, at 1:8.', 'query')
    if (String(query).includes('large')) throw fail(400, 'query_limit', 'The query took too long.')
    return { results: [`${String(query)} of ${teamId}`] }
  }
  queryAnswers(app.world).kinds.HogQLQuery = answer
  queryAnswers(app.world).kinds.EventsQuery = answer
  const go = async () => {
    await waitFor(() => expect(waiting).not.toHaveLength(0))
    act(() => waiting.splice(0).forEach((resolve) => resolve()))
  }
  return { ...app, go }
}

test('sends the query with its overrides, and asks for new numbers only on request', async () => {
  const spec = { ...sql('a'), filtersOverride: { date_from: '-1d' }, variablesOverride: { v: 1 } }
  const { world, user } = setUp(spec)
  await screen.findByText('a of 1')
  const body = { query: spec.query, filters_override: { date_from: '-1d' }, variables_override: { v: 1 } }
  expect(bodies(world)).toEqual([body])
  await user.click(screen.getByRole('button', { name: 'Refresh' }))
  await waitFor(() => expect(bodies(world)).toEqual([body, { ...body, refresh: 'force_blocking' }]))
  expect(run.data?.is_cached).toBe(false)
})

test('no query sends nothing', () => {
  const { world } = setUp(null)
  expect(screen.getByText('Nothing asked')).toBeTruthy()
  expect(bodies(world)).toEqual([])
})

test('stopping ends the request and says so, and running again works', async () => {
  const { go, user, rerender } = setUp(null)
  const signals: AbortSignal[] = []
  const server = globalThis.fetch
  vi.stubGlobal('fetch', (request: Request) => {
    signals.push(request.signal)
    return server(request)
  })
  rerender(<Probe spec={sql('slow')} />)
  await waitFor(() => expect(signals).toHaveLength(1))
  act(() => run.cancel())
  expect(await screen.findByText('Stopped')).toBeTruthy()
  expect(signals[0]?.aborted).toBe(true)
  await user.click(screen.getByRole('button', { name: 'Run again' }))
  await waitFor(() => expect(signals).toHaveLength(2))
  await go()
  expect(await screen.findByText('slow of 1')).toBeTruthy()
})

test('says when it waits for another long query, and asks no more once it is done', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  try {
    const { go, world } = setUp(sql('slow'))
    queryAnswers(world).waits = 'for_long'
    await act(() => vi.advanceTimersByTimeAsync(5500))
    expect(await screen.findByText('Waiting until another long query is done…')).toBeTruthy()
    queryAnswers(world).waits = null
    await act(() => vi.advanceTimersByTimeAsync(5500))
    expect(await screen.findByText('Calculating…')).toBeTruthy()
    await go()
    await screen.findByText('slow of 1')
    expect(run.waitsForLong).toBe(false)
  } finally {
    vi.useRealTimers()
  }
})

test('stopping a refresh keeps the numbers', async () => {
  const { rerender, world } = setUp(sql('a'))
  await screen.findByText('a of 1')
  queryAnswers(world).kinds.HogQLQuery = () => new Promise(() => undefined)
  act(() => run.refresh())
  await waitFor(() => expect(run.isRunning).toBe(true))
  act(() => run.cancel())
  await waitFor(() => expect(run.isRunning).toBe(false))
  rerender(<Probe spec={sql('a')} />)
  expect(screen.getByText('a of 1')).toBeTruthy()
  expect(run.isCancelled).toBe(false)
})

test('the last result stays pale while the next is calculated, but not in another project or for another kind', async () => {
  const { go, rerender } = setUp(sql('a'))
  await screen.findByText('a of 1')
  rerender(<Probe spec={sql('slow')} />)
  expect(screen.getByText('a of 1').closest('[aria-busy=true]')).toBeTruthy()
  expect(run.isOutdated).toBe(true)
  await go()
  expect(await screen.findByText('slow of 1')).toBeTruthy()
  rerender(<Probe spec={sql('slow')} teamId={7} />)
  expect(screen.queryByText('slow of 1')).toBeNull()
  await go()
  await screen.findByText('slow of 7')
  rerender(<Probe spec={{ query: { kind: 'EventsQuery', query: 'slow' } }} teamId={7} />)
  expect(screen.queryByText('slow of 7')).toBeNull()
})

test('says what is wrong, and offers to try again only where that can help', async () => {
  const { rerender, world } = setUp(sql('wrong'))
  expect(await screen.findByText('This query has a mistake')).toBeTruthy()
  expect(screen.getByText('Unknown column, at 1:8.')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull()
  // Once: a wrong query stays wrong.
  expect(bodies(world)).toHaveLength(1)
  rerender(<Probe spec={sql('large')} />)
  expect(await screen.findByText('This query is too large')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Try again' })).toBeTruthy()
})

test('a failed refresh leaves the old numbers and says that they are old', async () => {
  const { world } = setUp(sql('a'))
  await screen.findByText('a of 1')
  world.intercept = () => fail(503, 'unavailable', 'Too many queries are running.')
  world.requests = []
  act(() => run.refresh())
  expect(await screen.findByText('Could not refresh: Too many queries are running.')).toBeTruthy()
  // Trying again by itself would make a busy server busier.
  expect(bodies(world)).toHaveLength(1)
  expect(screen.getByText('a of 1')).toBeTruthy()
})

test('stopping the next query says so and offers to run it', async () => {
  const { go, rerender, user } = setUp(sql('a'))
  await screen.findByText('a of 1')
  rerender(<Probe spec={sql('slow')} />)
  act(() => run.cancel())
  expect(await screen.findByText('Stopped. This is the result from before.')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Run again' }))
  await go()
  expect(await screen.findByText('slow of 1')).toBeTruthy()
})

test('another view of the same kind does not get the result of the last one', async () => {
  const funnel = (funnelVizType: string, query: string) => ({
    query: { kind: 'EventsQuery', query, funnelsFilter: { funnelVizType } },
  })
  const { rerender } = setUp(funnel('steps', 'a'))
  await screen.findByText('a of 1')
  rerender(<Probe spec={funnel('steps', 'slow')} />)
  expect(run.data).toBeDefined()
  rerender(<Probe spec={funnel('time_to_convert', 'slow')} />)
  expect(run.data).toBeUndefined()
})

test('a chart that failed is tried again when it is shown in another way', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  function Chart({ broken }: { broken: boolean }) {
    if (broken) throw new Error('fault')
    return <p>Chart</p>
  }
  function View({ broken }: { broken: boolean }) {
    return <QueryView run={useQueryRun(1, sql('a'))}>{() => <Chart broken={broken} />}</QueryView>
  }
  const { rerender } = setUp(null)
  rerender(<View broken />)
  await screen.findByText('This part does not work')
  rerender(<View broken={false} />)
  expect(await screen.findByText('Chart')).toBeTruthy()
})

test('features answer their own queries, and a clash is not silent', async () => {
  const { world, rerender } = setUp(null)
  answerQueries(world, 'one', { ExampleQuery: ({ of }) => (of === 'x' ? { results: ['one'] } : undefined) })
  answerQueries(world, 'two', { ExampleQuery: ({ of }) => (of === 'z' ? undefined : { results: ['two'] }) })
  rerender(<Probe spec={{ query: { kind: 'ExampleQuery', of: 'y' } }} />)
  expect(await screen.findByText('two')).toBeTruthy()
  rerender(<Probe spec={{ query: { kind: 'ExampleQuery', of: 'x' } }} />)
  expect(await screen.findByText('The mocks of one and two both answer this ExampleQuery.')).toBeTruthy()
})
