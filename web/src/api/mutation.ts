import {
  type DefaultError,
  hashKey,
  // eslint-disable-next-line no-restricted-imports -- this is the one that all others use
  useMutation as useBaseMutation,
  type UseMutationOptions,
  type UseMutationResult,
} from '@tanstack/react-query'
import { useCallback, useRef } from 'react'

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
      const key = hashKey([args[0]])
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
