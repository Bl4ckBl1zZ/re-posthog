import { useQueryClient } from '@tanstack/react-query'
import { useCallback, useEffect, useRef, useState } from 'react'

import { toast } from '@/components/toast'

import { type Dashboard, dashboardQuery, type Tile, updateDashboard } from './api'
import { boxOf, NO_STEPS, redo, type Stand, type Steps, undo, withStep } from './history'

type Change = Pick<Tile, 'layouts'> & { group_key?: string | null }

const isAt = (tile: Tile, { group, ...place }: Stand) => {
  const { sm } = tile.layouts
  const stays = sm !== undefined && sm.x === place.x && sm.y === place.y && sm.w === place.w && sm.h === place.h
  return stays && (group === undefined || group === (tile.group_key ?? null))
}

/**
 * Keeps where the tiles stand: a change is seen at once and saves itself, one request after the other, and can be taken
 * back. What is not saved yet stays on top of what the server says meanwhile.
 */
export function useLayout(teamId: number, id: number) {
  const client = useQueryClient()
  const { queryKey } = dashboardQuery(teamId, id)
  const [steps, setSteps] = useState<Steps>(NO_STEPS)
  const [isSaving, setSaving] = useState(false)
  const waiting = useRef(new Map<number, Change>())
  const isSending = useRef(false)
  const key = JSON.stringify(queryKey)

  /** The dashboard with the changes that the server does not have yet. */
  const withWaiting = useCallback((dashboard: Dashboard): Dashboard => {
    if (waiting.current.size === 0) return dashboard
    return { ...dashboard, tiles: dashboard.tiles.map((tile) => ({ ...tile, ...waiting.current.get(tile.id) })) }
  }, [])

  const send = useCallback(async () => {
    if (isSending.current) return
    isSending.current = true
    setSaving(true)
    try {
      while (waiting.current.size > 0) {
        const sent = new Map(waiting.current)
        await updateDashboard(teamId, id, { tiles: [...sent].map(([tile, change]) => ({ id: tile, ...change })) })
        // One that was moved again meanwhile goes with the next request.
        for (const [tile, change] of sent) if (waiting.current.get(tile) === change) waiting.current.delete(tile)
      }
    } catch (error) {
      waiting.current.clear()
      setSteps(NO_STEPS)
      toast.error('The layout could not be saved', error instanceof Error ? error.message : undefined)
      // What is on the server is what counts.
      await client.invalidateQueries({ queryKey: JSON.parse(key) as unknown[] })
    } finally {
      isSending.current = false
      setSaving(false)
    }
  }, [client, teamId, id, key])

  /** Puts tiles there and saves it. Gives where they stood before, without those that stay. */
  const put = useCallback(
    (places: readonly Stand[]): { before: Stand[]; after: Stand[] } => {
      const query = JSON.parse(key) as typeof queryKey
      const dashboard = client.getQueryData<Dashboard>(query)
      const step: { before: Stand[]; after: Stand[] } = { before: [], after: [] }
      if (!dashboard) return step
      const byId = new Map(places.map((place) => [place.id, place]))
      const tiles = dashboard.tiles.map((tile) => {
        const place = byId.get(tile.id)
        if (!place || isAt(tile, place)) return tile
        const group = place.group === undefined ? {} : { group: tile.group_key ?? null }
        step.before.push({ id: tile.id, ...(tile.layouts.sm ? boxOf(tile.layouts.sm) : boxOf(place)), ...group })
        step.after.push(place)
        const change: Change = {
          layouts: { ...tile.layouts, sm: boxOf(place) },
          ...(place.group !== undefined && { group_key: place.group }),
        }
        waiting.current.set(tile.id, { ...waiting.current.get(tile.id), ...change })
        return { ...tile, ...change }
      })
      if (step.after.length === 0) return step
      client.setQueryData<Dashboard>(query, { ...dashboard, tiles })
      void send()
      return step
    },
    [client, key, send],
  )

  const move = useCallback(
    (places: readonly Stand[]) => {
      const step = put(places)
      if (step.after.length > 0) setSteps((before) => withStep(before, step))
    },
    [put],
  )

  const go = useCallback(
    (way: typeof undo) => {
      const dashboard = client.getQueryData<Dashboard>(JSON.parse(key) as typeof queryKey)
      const next = way(steps, new Set(dashboard?.tiles.map((tile) => tile.id)))
      if (!next) return
      setSteps(next.steps)
      put(next.places)
    },
    [client, key, put, steps],
  )

  useEffect(() => {
    if (!isSaving) return
    // Only while something is on its way. Everything else is saved already.
    const stay = (event: BeforeUnloadEvent) => event.preventDefault()
    window.addEventListener('beforeunload', stay)
    return () => window.removeEventListener('beforeunload', stay)
  }, [isSaving])

  return {
    isSaving,
    move,
    undo: () => go(undo),
    redo: () => go(redo),
    canUndo: steps.done.length > 0,
    canRedo: steps.undone.length > 0,
    withWaiting,
  }
}
