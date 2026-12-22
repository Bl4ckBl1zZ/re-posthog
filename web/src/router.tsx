import { useQuery } from '@tanstack/react-query'
import { createRootRoute, createRoute, createRouter, Outlet } from '@tanstack/react-router'

import { api } from './api/client'

const rootRoute = createRootRoute({
  component: Outlet,
  notFoundComponent: () => <p className="p-6">Page not found.</p>,
})

function Home() {
  const health = useQuery({
    queryKey: ['health'],
    queryFn: async () => {
      const { data } = await api.GET('/_health')
      if (!data) throw new Error('The server did not answer.')
      return data
    },
  })
  return (
    <main className="p-6">
      <h1 className="text-xl font-semibold">Analytics</h1>
      {health.isPending && <p className="text-muted">Connecting…</p>}
      {health.isError && <p className="text-danger">Cannot reach the server.</p>}
      {health.isSuccess && <p className="text-muted">Server version {health.data.version}</p>}
    </main>
  )
}

const homeRoute = createRoute({ getParentRoute: () => rootRoute, path: '/', component: Home })

export const router = createRouter({ routeTree: rootRoute.addChildren([homeRoute]) })

declare module '@tanstack/react-router' {
  interface Register {
    router: typeof router
  }
}
