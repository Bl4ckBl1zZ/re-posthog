import { screen, waitFor, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { comment, discussions, KIM } from './mock'

// Both parts need a page of a project. This one has nothing else that is needed here.
vi.mock('@/features/settings/access-page', async () => {
  const { Discussion, History } = await import('.')
  return {
    AccessControlPage: () => (
      <>
        <Discussion scope="Dashboard" itemId="1" />
        <History scope="FeatureFlag" itemId="11" />
      </>
    ),
  }
})

const PAGE = '/project/1/settings/access-control'
const COMMENTS = '/api/projects/1/comments/'
const discussion = async () => within(await screen.findByRole('region', { name: 'Discussion' }))

test('a comment with a mention, a task and its answer', async () => {
  const { user, world } = renderApp(PAGE)
  const part = await discussion()
  await part.findByText('Start the discussion!')
  await user.type(part.getByRole('textbox', { name: 'New comment' }), 'Look @ki')
  await user.click(await part.findByRole('option', { name: /Kim Sample/ }))
  await user.type(part.getByRole('textbox', { name: 'New comment' }), 'please')
  await user.click(part.getByRole('button', { name: 'Add as task' }))
  await part.findByText('Task')
  expect(sent(world, 'POST', COMMENTS)).toEqual([
    { content: 'Look @Kim Sample please', mentions: ['u2'], is_task: true, scope: 'Dashboard', item_id: '1' },
  ])
  // The box is empty again.
  expect(part.getByRole<HTMLTextAreaElement>('textbox', { name: 'New comment' }).value).toBe('')

  await user.click(part.getByRole('button', { name: 'Reply' }))
  await user.type(part.getByRole('textbox', { name: 'Reply' }), 'On it')
  await user.keyboard('{Control>}{Enter}{/Control}')
  await part.findByText('On it')
  expect(sent(world, 'POST', COMMENTS)[1]).toEqual({ content: 'On it', mentions: [], source_comment: 'c1', scope: 'Dashboard', item_id: '1' })
  await user.click(part.getByRole('checkbox', { name: 'Mark as complete' }))
  expect(await part.findByText('Completed')).toBeTruthy()
})

test('only the author changes a comment, and what is deleted can come back', async () => {
  const { user, world } = renderApp(PAGE, (start) => {
    const { uuid, name, email } = start.user
    discussions(start).comments = [
      comment({ id: 'a', content: 'by Kim' }),
      comment({ id: 'b', content: 'by me', created_by: { uuid, name, email } }),
    ]
  })
  const part = await discussion()
  await user.click(await part.findByRole('button', { name: 'Actions for the comment of Kim Sample' }))
  await screen.findByRole('menuitem', { name: 'Reply' })
  expect(screen.queryByRole('menuitem', { name: 'Delete' })).toBeNull()
  await user.keyboard('{Escape}')

  const own = { name: 'Actions for the comment of Robin Example' }
  await user.click(await part.findByRole('button', own))
  await user.click(await screen.findByRole('menuitem', { name: 'Edit' }))
  const box = await part.findByRole('textbox', { name: 'Edit comment' })
  await user.clear(box)
  await user.type(box, 'better')
  await user.click(part.getByRole('button', { name: 'Save' }))
  expect(await part.findByText('(edited)')).toBeTruthy()
  expect(sent(world, 'PATCH', `${COMMENTS}b/`)).toEqual([{ content: 'better', mentions: [] }])

  await user.click(await part.findByRole('button', own))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await waitFor(() => expect(part.queryByText('better')).toBeNull())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await part.findByText('better')).toBeTruthy()
})

test('reactions are counted, and taken back by a second press', async () => {
  const { user } = renderApp(PAGE, (start) => {
    discussions(start).comments = [comment({ id: 'a', content: 'Shipped', reactions: [{ emoji: '🎉', users: [KIM] }] })]
  })
  const part = await discussion()
  await user.click(await part.findByRole('button', { name: '🎉 from Kim Sample' }))
  await user.click(await part.findByRole('button', { name: '🎉 from Kim Sample, you' }))
  expect(await part.findByRole('button', { name: '🎉 from Kim Sample' })).toBeTruthy()
})

test('the history of one thing, with who, what and the values', async () => {
  const { user } = renderApp(PAGE)
  const part = within(await screen.findByRole('region', { name: 'Activity' }))
  const list = await part.findByRole('list', { name: 'Activity' })
  const entries = within(list).getAllByRole('listitem').filter((item) => item.parentElement === list)
  expect(entries).toHaveLength(1)
  expect(list.textContent).toContain('active from off to on')
  await user.click(part.getByRole('button', { name: 'Expand activity details' }))
  expect(part.getByRole('region', { name: 'Filters' }).textContent).toMatch(/removed: .*10.*added: .*50/)
})
