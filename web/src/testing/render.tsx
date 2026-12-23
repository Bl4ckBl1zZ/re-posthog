import { QueryClientProvider } from '@tanstack/react-query'
import { createMemoryHistory } from '@tanstack/react-router'
import { render } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import type { ReactElement } from 'react'
import { vi } from 'vitest'

import { App, createApp } from '@/app'
import { TooltipProvider } from '@/components/tooltip'

import { mockFeatures } from './features'
import { createMockServer } from './mock'
import { createWorld, type World } from './world'

/** Sends all requests of this test to a fresh fake server. */
export function startMock(prepare?: (world: World) => void): World {
  const world = createWorld()
  prepare?.(world)
  const server = createMockServer(world, mockFeatures)
  vi.stubGlobal('fetch', (input: Request) => server(input))
  return world
}

/** Opens a page of the whole app, as a browser would. */
export function renderApp(path: string, prepare?: (world: World) => void) {
  const world = startMock(prepare)
  const app = createApp(createMemoryHistory({ initialEntries: [path] }))
  render(<App app={app} />)
  return { world, router: app.router, client: app.queryClient, user: userEvent.setup() }
}

/** Renders one component that asks the server for data but needs no page. */
export function renderWithData(element: ReactElement) {
  const world = startMock()
  // With the rules of the app, such as what is tried again.
  const client = createApp(createMemoryHistory()).queryClient
  const wrap = (child: ReactElement) => (
    <QueryClientProvider client={client}>
      <TooltipProvider>{child}</TooltipProvider>
    </QueryClientProvider>
  )
  const { rerender } = render(wrap(element))
  return { world, user: userEvent.setup(), rerender: (next: ReactElement) => rerender(wrap(next)) }
}
