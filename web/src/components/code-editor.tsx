import { lazy, Suspense } from 'react'

import type { CodeEditorProps } from './code-editor-impl'
import { Skeleton } from './states'

const Editor = lazy(() => import('./code-editor-impl'))

/** Text editor for SQL and JSON-like code. Loads on first use, about 120 kB. */
export function CodeEditor(props: CodeEditorProps) {
  return (
    <Suspense fallback={<Skeleton className="h-40 w-full" />}>
      <Editor {...props} />
    </Suspense>
  )
}
