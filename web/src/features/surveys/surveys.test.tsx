import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { partsOf } from './draft-review'
import { unreachable } from './flow'
import { surveys } from './mock'
import { moveQuestion, newQuestion, nextStep, type Question, readChoices, removeQuestion, withLength, withNewChoice, withoutEmpty } from './model'
import { trendOf } from './question-results'
import { toBars, toSeries } from './results'
import { withAnswer } from './results-filters'
import { sqlOf } from './sql-dialog'
import { BLANK, draftOf, freeName, TEMPLATES } from './templates'

const ONE = '/project/1/surveys/0190aaaa-0000-7000-8000-000000000001'
const DRAFT = '/project/1/surveys/0190aaaa-0000-7000-8000-000000000002'

const open = (question: string, more: Partial<Question> = {}): Question => ({ type: 'open', question, ...more })

test('branches follow their questions', () => {
  const questions = [
    open('a', { branching: { type: 'specific_question', index: 2 } }),
    { ...newQuestion('single_choice'), question: 'b', branching: { type: 'response_based', responseValues: { 0: 0, 1: 'end' } } },
    open('c'),
  ] satisfies Question[]
  const moved = moveQuestion(questions, 2, 0)
  expect(moved.map(({ question }) => question)).toEqual(['c', 'a', 'b'])
  expect(moved[1]?.branching).toEqual({ type: 'specific_question', index: 0 })
  expect(moved[2]?.branching).toEqual({ type: 'response_based', responseValues: { 0: 1, 1: 'end' } })
  const removed = removeQuestion(questions, 0)
  expect(removed[0]?.branching).toEqual({ type: 'response_based', responseValues: { 0: 'next_question', 1: 'end' } })
  expect(removeQuestion(questions, 2)[0]?.branching).toBeNull()
})

test('the next step is the one of posthog-js', () => {
  const rating = (scale: number, responseValues: Record<string, number | 'end'>) =>
    [{ type: 'rating', question: 'a', scale, branching: { type: 'response_based', responseValues } }, open('b'), open('c')] satisfies Question[]
  const nps = rating(10, { promoters: 'end', detractors: 2 })
  expect([10, 9, 8, 7, 6, 0].map((score) => nextStep(nps, 0, score))).toEqual(['end', 'end', 1, 1, 2, 2])
  expect([1, 2].map((thumb) => nextStep(rating(2, { positive: 2, negative: 'end' }), 0, thumb))).toEqual([2, 'end'])
  expect([1, 3, 4, 5].map((score) => nextStep(rating(5, { negative: 2, neutral: 'end' }), 0, score))).toEqual([2, 'end', 1, 1])
  const choice: Question = {
    type: 'single_choice',
    question: 'a',
    choices: ['x', 'Other'],
    hasOpenChoice: true,
    branching: { type: 'response_based', responseValues: { 1: 'end' } },
  }
  expect(nextStep([choice, open('b')], 0, 'something else')).toBe('end')
  expect(nextStep([choice, open('b')], 0, 'x')).toBe(1)
  expect(nextStep([open('a')], 0, null)).toBe('end')
})

test('unfinished translations are not sent', () => {
  const question = open('a', { translations: { es: { question: '', choices: ['uno', ''] }, de: { question: 'A' } } })
  const { questions, translations } = withoutEmpty({ questions: [question], translations: { es: { name: '' } } })
  expect(questions?.[0]?.translations).toEqual({ de: { question: 'A' } })
  expect(translations).toEqual({})
})

test('charts have every day and every answer', () => {
  const [shown] = toSeries([
    { day: '2026-12-30', shown: 2, sent: 1, dismissed: 0 },
    { day: '2027-01-01', shown: 3, sent: 0, dismissed: 0 },
  ])
  expect(shown).toMatchObject({ days: ['2026-12-30', '2026-12-31', '2027-01-01'], data: [2, 0, 3], count: 5 })
  const stats = { question_type: 'rating', distribution: { '3': 4 } } as unknown as Parameters<typeof toBars>[0]
  const bars = toBars(stats, { type: 'rating', question: '', scale: 3 })
  expect(bars.map(({ label, count }) => [label, count])).toEqual([['1', 0], ['2', 0], ['3', 4]])
  const choices = { question_type: 'single_choice', distribution: { b: 1, '<other>': 2 } } as unknown as Parameters<typeof toBars>[0]
  const own = toBars(choices, { type: 'single_choice', question: '', choices: ['a', 'b', 'Other'], hasOpenChoice: true })
  // What people see, and what a filter takes.
  expect(own.map(({ look, breakdown_value: answer }) => [look?.label, answer])).toEqual([['Own answer', '<other>'], ['b', 'b'], ['a', 'a']])
})

test('templates are complete', () => {
  expect(new Set(TEMPLATES.map(({ id }) => id)).size).toBe(TEMPLATES.length)
  for (const template of [...TEMPLATES, BLANK]) {
    const draft = draftOf(template, {})
    expect(draft.questions.length).toBeGreaterThan(0)
    // Branches lead to questions that exist, and every question can be reached.
    expect(unreachable(draft.questions), template.id).toEqual([])
  }
  expect(draftOf(TEMPLATES[0]!, { backgroundColor: '#123456' }).appearance.backgroundColor).toBe('#123456')
  expect([freeName('A', []), freeName('A', ['A'])]).toEqual(['A', 'A 2'])
})

test('a list of choices can be pasted', () => {
  expect(readChoices('- One\n2. Two\n\nThree')).toEqual(['One', 'Two', 'Three'])
  expect(readChoices('One\nTwo', ['One'])).toEqual(['Two'])
  expect(withLength(open('a'), 'min_length', 5).validation).toEqual([{ type: 'min_length', value: 5 }])
})

test('an own answer stays the last choice', () => {
  const question: Question = {
    type: 'single_choice',
    question: 'Why?',
    choices: ['Price', 'Other'],
    hasOpenChoice: true,
    branching: { type: 'response_based', responseValues: { 0: 2, 1: 'end' } },
  }
  expect(withNewChoice(question)).toMatchObject({ choices: ['Price', '', 'Other'], branching: { responseValues: { 0: 2, 2: 'end' } } })
  expect(withNewChoice({ ...question, hasOpenChoice: false }).choices).toEqual(['Price', 'Other', ''])
})

test('questions behind the end are found', () => {
  expect(unreachable([open('a', { branching: { type: 'specific_question', index: 2 } }), open('b'), open('c')])).toEqual([1])
  expect(unreachable([open('a'), open('b')])).toEqual([])
})

const SAVED = { id: 's1', created_at: '2026-11-30T09:00:00Z', start_date: '2026-12-01T09:00:00Z' }

test('SQL and charts name each answer', () => {
  const questions = [open('a', { id: 'q1' }), { ...newQuestion('multiple_choice'), id: "q'2" }]
  const sql = sqlOf({ ...SAVED, questions })
  expect(sql).toContain("getSurveyResponse(0, 'q1') AS answer_1")
  expect(sql).toContain("getSurveyResponse(1, 'q\\'2', true) AS answer_2")
  expect(sql).toContain("timestamp >= '2026-12-01'")
  expect(sqlOf({ ...SAVED, questions }, 1)).not.toContain('answer_1')

  const question: Question = { id: 'q1', type: 'rating', question: 'a', scale: 3 }
  const survey = { ...SAVED, end_date: null } as unknown as Parameters<typeof trendOf>[0]['survey']
  const query = trendOf({ survey, question, index: 0, isScore: false, filter: { date_from: 'all', date_to: null } }, 'week', true)
  expect(query).toMatchObject({
    interval: 'week',
    dateRange: { date_from: '2026-12-01', date_to: null },
    compareFilter: { compare: true },
    trendsFilter: { formulaNodes: [{ formula: '(1 * A + 2 * B + 3 * C) / (A + B + C)' }] },
  })
  expect(query.series).toHaveLength(3)
})

test('one question has one filter', () => {
  const first = withAnswer(undefined, 'q1', { question_id: 'q1', operator: 'exact', value: ['9'] })
  const both = withAnswer(first, 'q2', { question_id: 'q2', operator: 'is_set' })
  expect(both).toHaveLength(2)
  expect(withAnswer(both, 'q1', null)).toEqual([{ question_id: 'q2', operator: 'is_set' }])
  expect(withAnswer(first, 'q1', null)).toBeUndefined()
})

test('a review says what to check', () => {
  const draft = draftOf(BLANK, {})
  const warned = (change: object) => partsOf({ ...draft, ...change }, null).flatMap(({ key, warning }) => (warning === undefined ? [] : [key]))
  expect(warned({})).toEqual(['when'])
  expect(warned({ conditions: { url: '/pricing' } })).toEqual([])
  expect(warned({ type: 'external_survey', questions: [open(' ')] })).toEqual(['what'])
  expect(warned({ conditions: { url: '/a' }, schedule: 'recurring', iteration_count: 10, iteration_frequency_days: 90 })).toEqual(['often'])
})

// --- List ----------------------------------------------------------------------------

const API = '/api/projects/1/surveys/'
const ID = '0190aaaa-0000-7000-8000-000000000001'
const DRAFT_ID = '0190aaaa-0000-7000-8000-000000000002'

const rowOf = async (name: string) => {
  const row = (await screen.findByRole('link', { name: new RegExp(`^${name}`) })).closest('tr')
  if (!row) throw new Error(`${name} is in no row`)
  return within(row)
}

test('launches from the row, after it says who will see it', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  await user.click((await rowOf('Checkout feedback')).getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Launch survey' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Launch this survey?' }))
  expect(dialog.getByText('Everybody sees it, on every page.')).toBeTruthy()
  expect(sent(world, 'POST', `${API}${DRAFT_ID}/launch/`)).toEqual([])
  await user.click(dialog.getByRole('button', { name: 'Launch' }))
  await waitFor(async () => expect((await rowOf('Checkout feedback')).getByText('Running')).toBeTruthy())
})

test('filters the list', async () => {
  const { user } = renderApp('/project/1/surveys')
  await rowOf('Checkout feedback')
  await user.click(screen.getByRole('combobox', { name: 'Status' }))
  await user.click(await screen.findByRole('option', { name: 'Running' }))
  await waitFor(() => expect(screen.queryByText('Checkout feedback')).toBeNull())
  await rowOf('Net promoter score')
})

test('a running survey stops when it is archived', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  await user.click((await rowOf('Net promoter score')).getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Archive' }))
  await user.click(await screen.findByRole('button', { name: 'Stop and archive' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${API}${ID}/`)).toHaveLength(1))
  expect(sent(world, 'PATCH', `${API}${ID}/`)[0]).toEqual({ archived: true, end_date: expect.any(String) as string })
})

test('deletes a survey, and brings it back', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  await user.click((await rowOf('Checkout feedback')).getByRole('button', { name: 'More' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete survey' }))
  await waitFor(() => expect(screen.queryByRole('link', { name: /^Checkout feedback/ })).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await rowOf('Checkout feedback')
  expect(sent(world, 'POST', `${API}${DRAFT_ID}/restore/`)).toHaveLength(1)
})

test('turns surveys on for the project', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  await user.click(await screen.findByRole('button', { name: 'Turn on surveys' }))
  expect(await screen.findByText('Surveys are on')).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([{ settings: { surveys_opt_in: true } }])
})

// --- Editors -------------------------------------------------------------------------

test('the guide goes from a template to a live survey', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  await rowOf('Checkout feedback')
  await user.click(screen.getByRole('link', { name: 'New survey' }))
  await user.click(await screen.findByRole('button', { name: /^More templates/ }))
  await user.click(await screen.findByRole('button', { name: /^Customer satisfaction/ }))
  const name = await screen.findByLabelText('Name')
  await user.clear(name)
  await user.type(name, 'After the checkout')
  await user.click(screen.getByRole('button', { name: 'Continue' }))
  await user.click(await screen.findByRole('radio', { name: /Specific pages/ }))
  await user.type(screen.getByLabelText('Page address'), '/done')
  await user.click(screen.getByRole('button', { name: 'Continue' }))
  await screen.findByRole('heading', { name: 'When should it appear?' })
  await user.click(screen.getByRole('button', { name: 'Launch survey' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Launch this survey?' }))
  expect(dialog.getByText('contains /done')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Launch' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Your survey is live' })).toBeTruthy()
  const [body] = sent(world, 'POST', API)
  expect(body).toMatchObject({ name: 'After the checkout', type: 'popover', conditions: { url: '/done', urlMatchType: 'icontains' } })
  expect(body).not.toHaveProperty('targeting')
}, 40_000)

test('a survey that is made from a flag is for its people', async () => {
  const { user, world } = renderApp('/project/1/surveys/new?flag=7&variant=test&editor=full')
  await user.click(await screen.findByRole('button', { name: /^More templates/ }))
  await user.click(await screen.findByRole('button', { name: /^Customer satisfaction/ }))
  await user.click(await screen.findByRole('button', { name: 'Save as draft' }))
  await waitFor(() => expect(sent(world, 'POST', API)).toHaveLength(1))
  expect(sent(world, 'POST', API)[0]).toMatchObject({ linked_flag_id: 7, conditions: { linkedFlagVariant: 'test' } })
}, 40_000)

test('the full editor sends only what was changed', async () => {
  const { user, world } = renderApp(`${DRAFT}/edit?editor=full`)
  await user.click(await screen.findByRole('button', { name: 'Completion conditions' }))
  await user.type(await screen.findByLabelText('Stop after this many responses'), '50')
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Checkout feedback' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}${DRAFT_ID}/`)).toEqual([{ responses_limit: 50 }])
}, 40_000)

test('a hosted page has a link and no conditions', async () => {
  const { user, world } = renderApp(`${DRAFT}/edit?editor=full`)
  await user.click(await screen.findByRole('radio', { name: /Hosted page/ }))
  expect(screen.queryByRole('button', { name: 'Display conditions' })).toBeNull()
  await user.click(screen.getByRole('switch', { name: /Other sites can show it/ }))
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  await screen.findByRole('heading', { level: 1, name: 'Checkout feedback' })
  expect(sent(world, 'PATCH', `${API}${DRAFT_ID}/`)).toEqual([{ type: 'external_survey', enable_iframe_embedding: true }])
}, 40_000)

// --- One survey ----------------------------------------------------------------------

test('a draft is reviewed before it is launched', async () => {
  const { user } = renderApp(DRAFT)
  expect(await screen.findByRole('region', { name: 'Who sees it' })).toBeTruthy()
  expect(screen.getByText('1 to check')).toBeTruthy()
  expect(screen.queryByRole('tab', { name: 'Responses' })).toBeNull()
  await user.click(screen.getByRole('button', { name: 'Launch survey' }))
  await user.click(await screen.findByRole('button', { name: 'Launch' }))
  expect(await screen.findByText('Running')).toBeTruthy()
  expect(await screen.findByRole('tab', { name: 'Responses' })).toBeTruthy()
})

test('stops and resumes, and asks before both', async () => {
  const { user, world } = renderApp(ONE)
  await user.click(await screen.findByRole('button', { name: 'Stop' }))
  await user.click(await screen.findByRole('button', { name: 'Stop survey' }))
  await user.click(await screen.findByRole('button', { name: 'Resume' }))
  await user.click(await screen.findByRole('button', { name: 'Resume survey' }))
  expect(await screen.findByRole('button', { name: 'Stop' })).toBeTruthy()
  expect(sent(world, 'PATCH', `${API}${ID}/`)).toEqual([{ end_date: null }])
})

test('counts each person once, and remembers that', async () => {
  const { user } = renderApp(ONE)
  const performance = within(await screen.findByRole('region', { name: 'Performance' }))
  expect(performance.getByText('40%')).toBeTruthy()
  await user.click(performance.getByRole('switch', { name: 'Count each person once' }))
  expect(await performance.findByText('30%')).toBeTruthy()
  expect(localStorage.getItem('survey-count-once')).toBe('false')
  expect(screen.getByText('41.7')).toBeTruthy()
  expect(await screen.findByText('Too slow')).toBeTruthy()
})

test('filters the results by an answer', async () => {
  const { user, world } = renderApp(`${ONE}?tab=responses`)
  await screen.findByText('Price, A dark theme')
  await user.click(screen.getByRole('button', { name: 'Filters' }))
  const question = within(await screen.findByRole('group', { name: 'Anything else?' }))
  await user.type(question.getByLabelText('Answer'), 'slow{Enter}')
  const wanted = JSON.stringify([{ question_id: 'q3', operator: 'icontains', value: ['slow'] }])
  await waitFor(() =>
    expect(world.requests.some(({ path, query }) => path === `${API}${ID}/responses/` && new URLSearchParams(query).get('answers') === wanted)).toBe(true),
  )
  await user.click(screen.getByRole('button', { name: 'Clear filters' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Clear filters' })).toBeNull())
})

test('a filter in the address counts, and hides what does not fit', async () => {
  const answers = encodeURIComponent(JSON.stringify([{ question_id: 'q1', operator: 'exact', value: ['10'] }]))
  renderApp(`${ONE}?tab=responses&answers=${answers}`)
  expect(await screen.findByText('Great work')).toBeTruthy()
  expect(screen.queryByText('Too slow')).toBeNull()
  expect(screen.getByText('Responses (filtered)')).toBeTruthy()
})

test('leaves out a response, and shows it again', async () => {
  const { user, world } = renderApp(`${ONE}?tab=responses`)
  const row = (await screen.findByText('Price, A dark theme')).closest('tr')!
  await user.click(within(row).getByRole('button', { name: 'Leave out of the results' }))
  await waitFor(() => expect(screen.queryByText('Price, A dark theme')).toBeNull())
  expect(surveys(world).responses.map(({ archived }) => archived)).toEqual([false, true, false])
  await user.click(screen.getByRole('button', { name: 'Filters' }))
  await user.click(await screen.findByRole('switch', { name: 'Show responses that are left out' }))
  expect(await screen.findByText('Left out')).toBeTruthy()
})

test('a response opens to its person and recording', async () => {
  const { user } = renderApp(`${ONE}?tab=responses`)
  const row = (await screen.findByText('Too slow')).closest('tr')!
  // A link that opens a card first.
  expect(within(row).getByRole('button', { name: 'visitor-2' }).getAttribute('href')).toContain('/persons/0190cccc-0000-7000-8000-000000000002')
  await user.click(within(row).getByRole('button', { name: 'Show details' }))
  expect(await screen.findByRole('button', { name: 'View recording' })).toBeTruthy()
  expect(screen.getAllByText('Chrome').length).toBeGreaterThan(0)
})

test('the name is changed in place', async () => {
  const { user, world } = renderApp(ONE)
  await user.click(within(await screen.findByRole('heading', { level: 1 })).getByRole('button'))
  const box = await screen.findByRole('textbox', { name: /name/i })
  await user.clear(box)
  await user.type(box, 'Score{Enter}')
  await waitFor(() => expect(sent(world, 'PATCH', `${API}${ID}/`)).toEqual([{ name: 'Score' }]))
})
