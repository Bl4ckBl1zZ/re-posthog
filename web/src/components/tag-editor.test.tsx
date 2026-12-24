import { screen, waitFor } from '@testing-library/react'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { renderInProject, renderWithData } from '@/testing/render'

import { BulkBar } from './bulk-bar'
import { TagEditor, toKnownTag } from './tag-editor'
import { toast, Toaster } from './toast'

function Tags({ onChange }: { onChange: (tags: string[]) => Promise<unknown> }) {
  const [tags, setTags] = useState(['core'])
  return (
    <TagEditor
      tags={tags}
      onChange={async (next) => {
        await onChange(next)
        setTags(next)
      }}
    />
  )
}

test('suggests the tags of the project, and does not make the same one twice', async () => {
  const onChange = vi.fn(() => Promise.resolve())
  const { user } = renderInProject(<Tags onChange={onChange} />)
  await user.click(await screen.findByRole('button', { name: 'Edit tags: core' }))
  const box = await screen.findByRole('combobox', { name: 'Tags' })
  await user.type(box, 'mark')
  await user.click(await screen.findByRole('option', { name: 'marketing' }))
  await waitFor(() => expect(onChange).toHaveBeenLastCalledWith(['core', 'marketing']))
  await user.type(box, 'new one')
  await user.click(await screen.findByRole('option', { name: /^new one/ }))
  await waitFor(() => expect(onChange).toHaveBeenLastCalledWith(['core', 'marketing', 'new one']))
  expect(toKnownTag(' growth ', ['Growth'])).toBe('Growth')
  expect(toKnownTag('other', ['Growth'])).toBe('other')
})

test('goes back to what is stored when the server refuses, and only shows it to those who may not change it', async () => {
  const { user } = renderInProject(
    <>
      <Tags onChange={() => Promise.reject(new Error('No.'))} />
      <TagEditor tags={[]} onChange={() => Promise.resolve()} canEdit={false} />
      <Toaster />
    </>,
  )
  expect(await screen.findByText('No tags')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Edit tags: core' }))
  await user.click(await screen.findByRole('button', { name: 'Remove core' }))
  expect(await screen.findByText('The tags were not saved')).toBeTruthy()
  expect(await screen.findByRole('button', { name: 'Remove core' })).toBeTruthy()
})

test('the bar for many rows is there only while some are ticked', async () => {
  const onClear = vi.fn()
  const { user, rerender } = renderWithData(<BulkBar count={0} onClear={onClear}><button>Delete</button></BulkBar>)
  expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull()
  rerender(<BulkBar count={2} onClear={onClear}><button>Delete</button></BulkBar>)
  expect(screen.getByRole('status').textContent).toBe('2 items selected')
  await user.click(screen.getByRole('button', { name: 'Clear' }))
  expect(onClear).toHaveBeenCalledOnce()
})

test('undo says whether it worked', async () => {
  const { user } = renderWithData(<Toaster />)
  toast.undo('Dashboard deleted', () => Promise.resolve())
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByText('Undone')).toBeTruthy()
  toast.undo('Flag deleted', () => Promise.reject(new Error('It is gone.')))
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  expect(await screen.findByText('It is gone.')).toBeTruthy()
})
