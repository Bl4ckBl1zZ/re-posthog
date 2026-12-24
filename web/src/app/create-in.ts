import { useQueryClient } from '@tanstack/react-query'
import { useRouterState } from '@tanstack/react-router'
import { useEffect, useRef } from 'react'

import { toast } from '@/components/toast'

import { moveThings } from './api'
import { KINDS } from './kinds'
import { belowProject } from './place'
import { useTeamId } from './session'

/** What is being made for a folder, from "New…" in its menu until the page of the new thing opens. */
let waiting: { type: string; page: string; folder: string } | null = null

/** Kinds with a page of their own for a new one. The others open a dialog, from which there is no telling what was made. */
export const CREATABLE = KINDS.filter(({ inFolders, create }) => inFolders && create?.endsWith('/new'))

/** The thing goes into this folder once it is saved. */
export function createIn(type: string, folder: string) {
  const page = KINDS.find((kind) => kind.type === type)?.create
  if (page !== undefined) waiting = { type, page, folder }
}

/** The id in the address of a page, if it is one of this kind: `insights/abc` has `abc`. */
export function madeAt(path: string, page: string): string | undefined {
  const list = page.replace(/\/new$/, '')
  const [first, id, ...more] = path.split('/')
  return first === list && id !== undefined && id !== '' && id !== 'new' && more.length <= 1 ? decodeURIComponent(id) : undefined
}

/** Stands once in the frame. */
export function useCreateIn() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const path = useRouterState({ select: (state) => belowProject(state.location.pathname) })
  const before = useRef(path)
  useEffect(() => {
    const from = before.current
    before.current = path
    if (!waiting || path === waiting.page || from === path) return
    const { type, page, folder } = waiting
    waiting = null
    const ref = from === page ? madeAt(path, page) : undefined
    if (ref === undefined) return
    moveThings(teamId, [{ type, ref }], folder).then(
      () => client.invalidateQueries({ queryKey: ['folders', teamId] }),
      (error: unknown) => toast.error(`It was saved, but not in ${folder}`, error instanceof Error ? error.message : undefined),
    )
  }, [path, teamId, client])
}
