import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'

import { toBars, toSeries } from './results'
import { surveys } from './mock'
import { moveQuestion, newQuestion, nextStep, type Question, removeQuestion, withoutEmpty } from './model'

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
})

test('makes a survey from a template', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  expect(await screen.findByText('Checkout feedback')).toBeTruthy()
  await user.click(screen.getByRole('link', { name: 'New survey' }))
  await user.click(await screen.findByRole('button', { name: /Customer satisfaction/ }))
  const name = await screen.findByLabelText('Name')
  await user.clear(name)
  await user.type(name, 'Checkout feedback')
  await user.type(screen.getByPlaceholderText('/pricing'), '/done')
  const preview = within(screen.getByRole('region', { name: 'Preview' }))
  await user.click(preview.getByRole('button', { name: 'Rate 5' }))
  await user.click(preview.getByRole('button', { name: 'Submit' }))
  expect(preview.getByText('What could be better?')).toBeTruthy()

  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  expect(await screen.findByText('There is already a survey with this name.')).toBeTruthy()
  await user.type(name, ' 2')
  await user.click(screen.getByRole('button', { name: 'Save as draft' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Checkout feedback 2' })).toBeTruthy()
  const sent = world.requests.filter(({ method }) => method === 'POST').at(-1)?.body
  expect(sent).toMatchObject({ type: 'popover', conditions: { url: '/done', urlMatchType: 'icontains' }, schedule: 'once' })
  expect(sent).not.toHaveProperty('targeting')
}, 40_000)

test('sends only what was changed', async () => {
  const { user, world } = renderApp(`${DRAFT}/edit`)
  await user.type(await screen.findByLabelText('Stop after this many responses'), '50')
  await user.click(screen.getByRole('button', { name: 'Limit to some people' }))
  const percentage = screen.getByLabelText('Percentage of them')
  await user.clear(percentage)
  await user.type(percentage, '20')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Checkout feedback' })).toBeTruthy()
  expect(world.requests.find(({ method }) => method === 'PATCH')?.body).toEqual({
    responses_limit: 50,
    targeting_flag_filters: { groups: [{ properties: [], rollout_percentage: 20 }] },
  })
}, 40_000)

test('launches, stops and resumes', async () => {
  const { user, world } = renderApp(DRAFT)
  await user.click(await screen.findByRole('button', { name: 'Launch' }))
  expect(await screen.findByText('Running')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Stop' }))
  await user.click(await screen.findByRole('button', { name: 'Stop survey' }))
  await user.click(await screen.findByRole('button', { name: 'Resume' }))
  expect(await screen.findByText('Running')).toBeTruthy()
  expect(world.requests.find(({ method }) => method === 'PATCH')?.body).toEqual({ end_date: null })
})

test('shows results and leaves out a response', async () => {
  const { user, world } = renderApp(ONE)
  expect(await screen.findByText('Net promoter score', { selector: 'dt' })).toBeTruthy()
  expect(screen.getByText('41.7')).toBeTruthy()
  expect(await screen.findByText('Too slow')).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Responses' }))
  const row = (await screen.findByText('Price, A dark theme')).closest('tr')!
  await user.click(within(row).getByRole('button', { name: 'Leave out of the results' }))
  await waitFor(() => expect(screen.queryByText('Price, A dark theme')).toBeNull())
  expect(surveys(world).responses.map(({ archived }) => archived)).toEqual([false, true, false])
})

test('turns surveys on for the project', async () => {
  const { user, world } = renderApp('/project/1/surveys')
  await user.click(await screen.findByRole('button', { name: 'Turn on surveys' }))
  expect(await screen.findByText('Surveys are on')).toBeTruthy()
  expect(world.requests.find(({ method }) => method === 'PATCH')?.body).toEqual({ settings: { surveys_opt_in: true } })
})

test('deletes a survey', async () => {
  const { user } = renderApp(DRAFT)
  await user.click(await screen.findByRole('button', { name: 'More actions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete survey' }))
  expect(await screen.findByRole('heading', { level: 1, name: 'Surveys' })).toBeTruthy()
  await waitFor(() => expect(screen.queryByText('Checkout feedback')).toBeNull())
})

test('a page of its own has a link and no conditions', async () => {
  const { user, world } = renderApp(`${DRAFT}/edit`)
  await user.type(await screen.findByPlaceholderText('/pricing'), '/done')
  await user.click(screen.getByRole('radio', { name: /Page of its own/ }))
  expect(screen.queryByPlaceholderText('/pricing')).toBeNull()
  await user.click(screen.getByRole('switch', { name: /Other sites can show it/ }))
  await user.click(screen.getByRole('switch', { name: /Spread the responses/ }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText(`${window.location.origin}/external_surveys/0190aaaa-0000-7000-8000-000000000002`)).toBeTruthy()
  // The draft had no conditions, so there is nothing to clear.
  expect(world.requests.find(({ method }) => method === 'PATCH')?.body).toEqual({
    type: 'external_survey',
    enable_iframe_embedding: true,
    response_sampling_limit: 100,
    response_sampling_interval: 1,
    response_sampling_interval_type: 'week',
  })
}, 40_000)
