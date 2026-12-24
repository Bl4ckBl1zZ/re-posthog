import { act, waitFor } from '@testing-library/react'
import { Component, type ReactNode, useEffect, useState } from 'react'
import { expect, test, vi } from 'vitest'

import type { QueryNode } from '@/api/query'
import { completeGroups, toGroups } from '@/components/property-filter/groups'
import { renderInProject } from '@/testing/render'

import stored from '../../../../fixtures/insights/stored.json'
import refused from '../../../../fixtures/insights/stored-refused.json'
import { QueryEditor } from './editor'
import { describeQuery, formulasOf, type InsightQuery, isInsightQuery, runnable, sourceOf, typeOf, withSource } from './query'

/** Queries as PostHog stores them. `crates/api/tests/insights/stored.rs` sends them through the server. */
const queries = Object.entries(stored as Record<string, { form: string; stored: unknown }>)
  .filter(([, { form }]) => form === 'query')
  .map(([id, entry]) => [id, entry.stored as QueryNode] as const)

const insights = queries
  .map(([id, query]) => [id, sourceOf(query)] as const)
  .filter((item): item is [string, InsightQuery] => isInsightQuery(item[1]))

test('saved without a change, a query stays the same', () => {
  for (const [id, query] of queries) {
    const source = sourceOf(query)
    const expected = source === query && isInsightQuery(query) ? { kind: 'InsightVizNode', source: query } : query
    expect(withSource(query, source), id).toEqual(expected)
    expect(describeQuery(query), id).not.toBe('')
    expect(typeOf(query), id).toBeTruthy()
  }
})

/** Without what only changes how a result is drawn, and with lists of conditions as groups. */
function meaning(query: InsightQuery) {
  const { properties, trendsFilter, ...rest } = query
  const groups = completeGroups(toGroups(properties))
  const { formula: _one, formulas: _many, formulaNodes: _nodes, ...look } = trendsFilter ?? {}
  return { ...rest, properties: groups, look, formulas: formulasOf(trendsFilter ?? {}).filter(({ formula }) => formula !== '') }
}

/** The converter makes these count events, as PostHog does. In the editor, someone has only not chosen the property yet. */
const lacksProperty = ({ series }: InsightQuery) => series?.some((node) => node.math === 'sum' && !('math_property' in node))

test('opened, a query asks for the same as when it was saved', () => {
  const wrong: string[] = []
  for (const [id, query] of insights) {
    const sent = runnable(query)
    if (!sent) {
      if (!(id in refused || lacksProperty(query))) wrong.push(`${id} does not run`)
      continue
    }
    const before = meaning(query) as Record<string, unknown>
    const after = meaning(sent) as Record<string, unknown>
    for (const key of ['series', 'dateRange', 'interval', 'breakdownFilter', 'compareFilter', 'formulas', 'properties']) {
      if (JSON.stringify(before[key]) !== JSON.stringify(after[key])) wrong.push(`${id} ${key}: ${JSON.stringify(before[key])} became ${JSON.stringify(after[key])}`)
    }
  }
  expect(wrong).toEqual([])
})

/** The names of the fields in it. Queries with the same ones look alike in the editor. */
function fieldsOf(value: unknown, path = ''): string[] {
  if (Array.isArray(value)) return value.flatMap((item) => fieldsOf(item, `${path}[]`))
  if (typeof value !== 'object' || value === null) return [path]
  return Object.entries(value).flatMap(([key, item]) => fieldsOf(item, `${path}.${key}`))
}
const ofEachForm = [...new Map(insights.map((item) => [[...new Set(fieldsOf(item[1]))].sort().join(), item])).values()]

/** Tells which editor broke, so that the others are still tried. */
class Guard extends Component<{ onBreak: (error: unknown) => void; children: ReactNode }, { isBroken: boolean }> {
  override state = { isBroken: false }
  static getDerivedStateFromError() {
    return { isBroken: true }
  }
  override componentDidCatch(error: unknown) {
    this.props.onBreak(error)
  }
  override render() {
    return this.state.isBroken ? null : this.props.children
  }
}

test('the editor shows every form of query, and changes nothing by itself', async () => {
  const wrong: string[] = []
  const onChange = vi.fn()
  const show: { next?: (index: number) => void } = {}
  // One page for all, as a page for each would take minutes.
  function Editors() {
    const [index, setIndex] = useState(0)
    useEffect(() => {
      show.next = setIndex
    }, [])
    const [id, query] = ofEachForm[index]!
    return (
      <Guard key={id} onBreak={(error) => wrong.push(`${id}: ${String(error).slice(0, 200)}`)}>
        <QueryEditor teamId={1} query={query} onChange={onChange} />
      </Guard>
    )
  }
  renderInProject(<Editors />)
  await waitFor(() => expect(show.next).toBeDefined())
  for (const [index, [id]] of ofEachForm.entries()) {
    // Without a pause nothing is freed, and the test needs more than 2 GB.
    if (index % 20 === 19) await act(() => new Promise<void>((done) => setTimeout(done)))
    act(() => show.next?.(index))
    if (onChange.mock.calls.length > 0) wrong.push(`${id} was changed`)
    onChange.mockClear()
  }
  expect(wrong).toEqual([])
}, 60_000)
