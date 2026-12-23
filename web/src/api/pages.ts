import { type QueryKey, useInfiniteQuery } from '@tanstack/react-query'

import { type Page, request, type RequestOptions } from './request'

/** The address of the next page as a path. Behind a proxy the server may not know its own name. */
function toPath(next: string): string {
  const { pathname, search } = new URL(next, window.location.origin)
  return pathname + search
}

export interface Pages<T> {
  /** All rows so far. `undefined` while the first page loads. */
  rows: T[] | undefined
  error: Error | null
  refetch: () => void
  /** For `<DataTable more>`. */
  more: MoreRows
}

export interface MoreRows {
  hasMore: boolean
  isLoading: boolean
  /** The rows before stay, and `load` tries again. */
  error: Error | null
  load: () => void
}

/**
 * A list that the server gives out in pages. Follows `next`, whatever kind of cursor is in it.
 * The key needs everything that is in `query`, as always.
 */
export function usePages<T>(queryKey: QueryKey, path: string, query?: RequestOptions['query']): Pages<T> {
  const list = useInfiniteQuery({
    queryKey,
    queryFn: ({ pageParam, signal }) =>
      pageParam === null
        ? request<Page<T>>('GET', path, { ...(query && { query }), signal })
        : request<Page<T>>('GET', pageParam, { signal }),
    initialPageParam: null as string | null,
    getNextPageParam: ({ next }) => (next === null ? null : toPath(next)),
  })
  return {
    rows: list.data?.pages.flatMap(({ results }) => results),
    error: list.isFetchNextPageError ? null : list.error,
    refetch: () => void list.refetch(),
    more: {
      hasMore: list.hasNextPage,
      isLoading: list.isFetchingNextPage,
      error: list.isFetchNextPageError ? list.error : null,
      load: () => void list.fetchNextPage(),
    },
  }
}
