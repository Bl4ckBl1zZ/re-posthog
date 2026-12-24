import { lazy, Suspense } from 'react'

import { Skeleton } from '@/components/states'

import type { SqlEditorProps } from './sql-editor-impl'

export type { Help, SqlEditorHandle } from './sql-editor-impl'

const Editor = lazy(() => import('./sql-editor-impl'))

/** The editor of the SQL page. Loads on first use. */
export function SqlEditor(props: SqlEditorProps) {
  return (
    <Suspense fallback={<div className="p-3"><Skeleton className="h-24 w-full" /></div>}>
      <Editor {...props} />
    </Suspense>
  )
}
