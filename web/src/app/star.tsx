import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useRouterState } from '@tanstack/react-router'
import { Star } from 'lucide-react'
import { useEffect } from 'react'

import { useMutation } from '@/api/mutation'
import { IconButton } from '@/components/button'
import { toast } from '@/components/toast'

import { addRecent, addStar, orderStars, type RecentItem, recentQuery, removeStar, type StarredItem, starredQuery, type Thing } from './api'
import { kindOf, typeOf } from './kinds'
import { belowProject } from './place'
import { useTeamId } from './session'

type NewStar = Omit<StarredItem, 'id'>

/** Also by the address: an insight has a number and a short id, and a page may know either. */
export const isSame = (item: Thing & { href?: string }, other: Thing & { href?: string }) =>
  (item.type === typeOf(other.type) && item.ref === other.ref) || (item.href !== undefined && item.href !== '' && item.href === other.href)

/** What this person has starred, with everything that changes it. The list changes at once, and goes back if the server says no. */
export function useStars() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { queryKey } = starredQuery(teamId)
  const stars = useQuery(starredQuery(teamId))
  const items = stars.data ?? []

  /** Shows the new list, and gives the way back. */
  const show = async (next: (items: StarredItem[]) => StarredItem[]) => {
    await client.cancelQueries({ queryKey })
    const before = client.getQueryData(queryKey)
    if (before) client.setQueryData(queryKey, next(before))
    return { before }
  }
  const back = (error: Error, _: unknown, shown: { before: StarredItem[] | undefined } | undefined) => {
    client.setQueryData(queryKey, shown?.before)
    toast.error('Your starred items could not be changed', error.message)
  }
  const settle = () => client.invalidateQueries({ queryKey })

  const add = useMutation({
    mutationFn: (item: NewStar) => addStar(teamId, item),
    onMutate: (item) => show((all) => [...all, { ...item, id: -Date.now() }]),
    onError: back,
    onSettled: settle,
  })
  const remove = useMutation({
    mutationFn: ({ id }: StarredItem) => removeStar(teamId, id),
    onMutate: ({ id }) => show((all) => all.filter((item) => item.id !== id)),
    onError: back,
    onSettled: settle,
  })
  const order = useMutation({
    mutationFn: (ids: number[]) => orderStars(teamId, ids),
    onMutate: (ids) => show((all) => [...all].sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id))),
    onError: back,
    onSettled: settle,
  })

  const find = (item: Thing & { href?: string }) => items.find((star) => isSame(star, item))
  const toStar = ({ type, ref, name, href }: NewStar): NewStar => ({ type: typeOf(type), ref, name, href: belowProject(href) })
  return {
    items,
    isLoading: stars.isPending,
    error: stars.error,
    find,
    /** Stars it, or takes the star away. */
    toggle: (item: NewStar) => {
      const wanted = toStar(item)
      const star = find(wanted)
      // One that is still being saved has no id yet.
      if (star && star.id < 0) return
      if (star) remove.mutate(star)
      else add.mutate(wanted)
    },
    remove: (item: StarredItem) => item.id > 0 && remove.mutate(item),
    order: (ids: number[]) => ids.every((id) => id > 0) && order.mutate(ids),
    isSaving: add.isPending || remove.isPending || order.isPending,
  }
}

interface StarButtonProps extends Thing {
  name: string
  /** Of its page. With or without the project. */
  href: string
}

/** Puts something into the starred ones of this person, at the top of the sidebar. */
export function StarButton({ type, ref, name, href }: StarButtonProps) {
  const stars = useStars()
  const item = { type: typeOf(type), ref: String(ref), name, href: belowProject(href) }
  const isStarred = stars.find(item) !== undefined
  return (
    <IconButton
      label={isStarred ? 'Remove from starred' : 'Add to starred'}
      aria-pressed={isStarred}
      icon={<Star size={16} className={isStarred ? 'fill-current text-warning' : undefined} aria-hidden />}
      onClick={() => stars.toggle(item)}
    />
  )
}

/**
 * Notes that this person has opened something, for "Recents" in the sidebar and the palette. For the page
 * of the thing itself, once its name is known. Until then give an empty name.
 */
export function useRecent(type: string, ref: string, name: string): void {
  const teamId = useTeamId()
  const client = useQueryClient()
  const path = useRouterState({ select: (state) => state.location.pathname })
  const kind = kindOf(type)
  const known = typeOf(type)
  const href = kind ? kind.path(encodeURIComponent(ref), encodeURIComponent(name)) : belowProject(path)
  useEffect(() => {
    if (ref === '' || name === '') return
    // Not what somebody only passes through.
    const timer = setTimeout(() => {
      const item = { type: known, ref, name, href }
      addRecent(teamId, item).then(
        () =>
          client.setQueryData(recentQuery(teamId).queryKey, (before: RecentItem[] | undefined) =>
            before && [{ ...item, viewed_at: new Date().toISOString() }, ...before.filter((other) => !isSame(other, item))].slice(0, 15),
          ),
        // The page works without it.
        () => undefined,
      )
    }, 1000)
    return () => clearTimeout(timer)
    // A new name is no new visit. The server knows the current one.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, teamId, known, ref, name === ''])
}
