import { screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { renderWithData } from '@/testing/render'

import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from './scene'
import { Toaster } from './toast'

const frame = vi.hoisted(() => ({ host: null as HTMLElement | null, toggle: vi.fn() }))
vi.mock('@/app/scene-panel', () => ({
  useScenePanel: () => ({ open: frame.host !== null, toggle: frame.toggle }),
  useScenePanelHost: () => frame.host,
}))

beforeEach(() => {
  frame.host = null
  frame.toggle.mockClear()
})
afterEach(() => frame.host?.remove())

const openPanel = () => {
  frame.host = document.body.appendChild(document.createElement('div'))
}

test('a click on the name edits it: Enter saves once, Escape gives up', async () => {
  const onRename = vi.fn(() => Promise.resolve())
  const { user } = renderWithData(<SceneHeader name="Sales" onRename={onRename} />)
  await user.click(screen.getByRole('button', { name: 'Sales' }))
  await user.clear(screen.getByRole('textbox', { name: 'Name' }))
  await user.keyboard('Orders{Escape}')
  expect(onRename).not.toHaveBeenCalled()
  await user.click(screen.getByRole('button', { name: 'Sales' }))
  await user.clear(screen.getByRole('textbox', { name: 'Name' }))
  await user.keyboard(' Orders {Enter}')
  expect(onRename.mock.calls).toEqual([['Orders']])
  // Shown before the server has answered.
  expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Orders')
})

test('a new thing starts with its name in the box, and only once', async () => {
  const onRename = vi.fn(() => Promise.resolve())
  const { user, rerender } = renderWithData(<SceneHeader name="" onRename={onRename} startEditing />)
  expect(document.activeElement).toBe(screen.getByRole('textbox', { name: 'Name' }))
  await user.keyboard('Orders{Enter}')
  expect(onRename.mock.calls).toEqual([['Orders']])
  rerender(<SceneHeader name="Orders" onRename={onRename} startEditing />)
  expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull()
  expect(screen.getByRole('button', { name: 'Orders' })).toBeTruthy()
})

test('nobody starts to edit what they may not change', () => {
  renderWithData(<SceneHeader name="Sales" onRename={() => Promise.resolve()} canEdit={false} startEditing />)
  expect(screen.queryByRole('textbox')).toBeNull()
})

test('leaving the box saves, and a name that is empty or the same is not sent', async () => {
  const onRename = vi.fn(() => Promise.resolve())
  const { user } = renderWithData(<SceneHeader name="Sales" onRename={onRename} />)
  await user.click(screen.getByRole('button', { name: 'Sales' }))
  await user.tab()
  await user.click(screen.getByRole('button', { name: 'Sales' }))
  await user.clear(screen.getByRole('textbox', { name: 'Name' }))
  await user.tab()
  expect(onRename).not.toHaveBeenCalled()
  await user.click(screen.getByRole('button', { name: 'Sales' }))
  await user.type(screen.getByRole('textbox', { name: 'Name' }), ' 2026')
  await user.tab()
  expect(onRename.mock.calls).toEqual([['Sales 2026']])
})

test('what was typed is not lost when the server refuses it', async () => {
  const onDescribe = vi.fn(() => Promise.reject(new Error('Too long.')))
  const { user } = renderWithData(
    <>
      <SceneHeader name="Sales" description="" onDescribe={onDescribe} />
      <Toaster />
    </>,
  )
  await user.click(screen.getByRole('button', { name: 'Enter description (optional)' }))
  await user.keyboard('By month{Enter}')
  expect(await screen.findByText('Too long.')).toBeTruthy()
  expect(screen.getByRole('textbox', { name: 'Description' })).toHaveProperty('value', 'By month')
})

test('is only text for those who may not change it', () => {
  renderWithData(<SceneHeader name="Sales" onRename={() => Promise.resolve()} description="By month" onDescribe={() => Promise.resolve()} canEdit={false} />)
  expect(screen.getByRole('heading', { level: 1, name: 'Sales' })).toBeTruthy()
  expect(screen.getByText('By month')).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Sales' })).toBeNull()
})

test('the description can be hidden, and stays so on other pages', async () => {
  const { user, rerender } = renderWithData(<SceneHeader name="Sales" description="By month" />)
  await user.click(screen.getByRole('button', { name: 'Hide description' }))
  expect(screen.queryByText('By month')).toBeNull()
  rerender(<SceneHeader key="other" name="Orders" description="By day" />)
  expect(screen.queryByText('By day')).toBeNull()
  expect(screen.getByRole('button', { name: 'Show description' })).toBeTruthy()
})

const Page = ({ onDelete }: { onDelete?: () => void }) => (
  <>
    <SceneHeader name="Sales" />
    {onDelete && (
      <ScenePanel>
        <ScenePanelSection title="Actions">
          <ScenePanelAction icon={null} label="Delete" onClick={onDelete} shortcut="mod+d" />
          <ScenePanelAction icon={null} label="Share" onClick={onDelete} disabledReason="Only for editors" />
        </ScenePanelSection>
      </ScenePanel>
    )}
  </>
)

test('the button for the panel is there only for a page that has one', async () => {
  const { user, rerender } = renderWithData(<Page />)
  expect(screen.queryByRole('button', { name: /panel/ })).toBeNull()
  rerender(<Page onDelete={vi.fn()} />)
  await user.click(await screen.findByRole('button', { name: /^Open the panel/ }))
  expect(frame.toggle).toHaveBeenCalledOnce()
  // Nothing of it loads while it is closed.
  expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull()
})

test('the panel stands in the place of the frame, and its actions run by click and by key', async () => {
  openPanel()
  const onDelete = vi.fn()
  const { user } = renderWithData(<Page onDelete={onDelete} />)
  const section = await screen.findByRole('region', { name: 'Actions' })
  expect(frame.host?.contains(section)).toBe(true)
  await user.click(screen.getByRole('button', { name: 'Delete' }))
  await user.keyboard('{Control>}d{/Control}')
  await waitFor(() => expect(onDelete).toHaveBeenCalledTimes(2))
  const share = screen.getByRole('button', { name: 'Share' })
  expect(share.getAttribute('aria-disabled')).toBe('true')
  await user.click(share)
  expect(onDelete).toHaveBeenCalledTimes(2)
})
