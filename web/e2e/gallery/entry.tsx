import { createMemoryHistory, createRootRoute, createRouter, Outlet, RouterProvider } from '@tanstack/react-router'
import { type ComponentType, lazy, Suspense } from 'react'

import { PageHeader } from '@/components/page'

/**
 * Each `<name>.gallery.tsx` next to a component or in a feature folder is the page `/gallery/<name>`.
 * `gallery.spec.ts` opens every one of them and takes a picture.
 */
const found = import.meta.glob<{ default: ComponentType }>('../../src/**/*.gallery.tsx')
const pages = new Map(
  Object.entries(found).map(([path, load]) => [path.replace(/^.*\/(.+)\.gallery\.tsx$/, '$1'), lazy(load)]),
)

/** Links need a router. They change the address of this one, which shows it, and lead nowhere. */
export function Entry({ name }: { name: string }) {
  const Example = pages.get(name)
  if (!Example) return <main className="p-4">No example with the name {name}.</main>
  const root = createRootRoute({
    component: () => (
      <main className="mx-auto flex max-w-5xl flex-col gap-5 p-4">
        <PageHeader title={name} />
        <Suspense>
          <Example />
        </Suspense>
        <Outlet />
      </main>
    ),
    notFoundComponent: () => null,
  })
  const router = createRouter({ routeTree: root, history: createMemoryHistory({ initialEntries: ['/'] }) })
  router.subscribe('onResolved', ({ toLocation }) => (document.body.dataset.address = toLocation.href))
  return <RouterProvider router={router as never} />
}
