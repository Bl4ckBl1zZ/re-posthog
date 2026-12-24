import { QueryClientProvider } from '@tanstack/react-query'
import { createMemoryHistory, createRootRoute, createRoute, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'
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

/**
 * Renders one component as a page of a project, for parts that ask for the project in the address or have links. Its router
 * knows only this page, under every address below `/project/1/`.
 */
export function renderInProject(element: ReactElement, path = '/project/1/page') {
  const world = startMock()
  const client = createApp(createMemoryHistory()).queryClient
  const root = createRootRoute({ component: Outlet })
  const project = createRoute({
    getParentRoute: () => root,
    path: '/project/$teamId',
    params: { parse: ({ teamId }: { teamId: string }) => ({ teamId: Number(teamId) }), stringify: ({ teamId }: { teamId: number }) => ({ teamId: String(teamId) }) },
    component: Outlet,
  })
  const page = createRoute({ getParentRoute: () => project, path: '$', component: () => element })
  const router = createRouter({ routeTree: root.addChildren([project.addChildren([page])]), history: createMemoryHistory({ initialEntries: [path] }) })
  const { unmount } = render(
    <QueryClientProvider client={client}>
      <TooltipProvider>
        <RouterProvider router={router as never} />
      </TooltipProvider>
    </QueryClientProvider>,
  )
  return { world, router, unmount, user: userEvent.setup() }
}
