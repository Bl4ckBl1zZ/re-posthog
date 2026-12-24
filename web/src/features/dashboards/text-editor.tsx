import { lazy, Suspense } from 'react'

import { Skeleton } from '@/components/states'

import type { TextEditorProps } from './text-editor-impl'

export type { TextEditorHandle } from './text-editor-impl'

const Editor = lazy(() => import('./text-editor-impl'))

/** A box for Markdown that shows the text as it will look. Loads on first use, with the editor that SQL has too. */
export function TextEditor(props: TextEditorProps) {
  return (
    <Suspense fallback={<Skeleton className="h-60 w-full" />}>
      <Editor {...props} />
    </Suspense>
  )
}
