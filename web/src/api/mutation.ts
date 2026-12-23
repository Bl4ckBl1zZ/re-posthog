import {
  type DefaultError,
  // eslint-disable-next-line no-restricted-imports -- this is the one that all others use
  useMutation as useBaseMutation,
  type UseMutationOptions,
  type UseMutationResult,
} from '@tanstack/react-query'
import { useCallback, useRef } from 'react'

const ids = new WeakMap<object, number>()
let lastId = 0

/** Equal for equal data. A file or a form is only equal to itself: its content is not in its fields. */
const keyOf = (variables: unknown): string =>
  JSON.stringify([variables], (_, value: unknown) => {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) return value
    if (Object.getPrototypeOf(value) === Object.prototype) {
      return Object.fromEntries(Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)))
    }
    if (!ids.has(value)) ids.set(value, ++lastId)
    return `object ${ids.get(value)}`
  })

/**
 * `useMutation` of TanStack Query, which sends the same thing only once at a time. A button shows
 * that it is busy a moment after the click, so a double click would otherwise make two of
 * everything. Different variables still run side by side.
 */
export function useMutation<Data = unknown, Failure = DefaultError, Variables = void, Context = unknown>(
  options: UseMutationOptions<Data, Failure, Variables, Context>,
): UseMutationResult<Data, Failure, Variables, Context> {
  const mutation = useBaseMutation(options)
  const start = mutation.mutateAsync
  const running = useRef(new Map<string, Promise<Data>>())
  const mutateAsync = useCallback<typeof start>(
    (...args) => {
      const key = keyOf(args[0])
      const before = running.current.get(key)
      if (before) return before
      const promise = start(...args).finally(() => running.current.delete(key))
      running.current.set(key, promise)
      return promise
    },
    [start],
  )
  const mutate = useCallback<typeof mutation.mutate>(
    // The error is in `mutation.error` and in `onError`.
    (...args) => void mutateAsync(...args).catch(() => undefined),
    [mutateAsync],
  )
  return { ...mutation, mutate, mutateAsync }
}
