import { queryOptions } from '@tanstack/react-query'

import { api, unwrap } from '@/api/client'
import type { components } from '@/api/schema'

type Schemas = components['schemas']
export type InstanceStatus = Schemas['InstanceStatus']
export type Job = Schemas['Job']
export type JobCount = Schemas['JobCount']
export type JobState = Schemas['JobState']
export type Deletion = Schemas['DataDeletion']

export const statusQuery = queryOptions({
  queryKey: ['instance', 'status'],
  queryFn: ({ signal }) => unwrap(api.GET('/api/instance/status', { signal })),
  refetchInterval: 15_000,
})

export const jobCountsQuery = queryOptions({
  queryKey: ['instance', 'job-counts'],
  queryFn: ({ signal }) => unwrap(api.GET('/api/instance/jobs/counts', { signal })),
  refetchInterval: 15_000,
})

/** The latest 100 with one state and kind. */
export const jobsQuery = (state: JobState, kind: string | undefined) =>
  queryOptions({
    queryKey: ['instance', 'jobs', state, kind],
    queryFn: async ({ signal }) => {
      const query = { state, ...(kind !== undefined && { kind }) }
      return (await unwrap(api.GET('/api/instance/jobs', { params: { query }, signal }))).results
    },
    refetchInterval: 15_000,
  })

export const retryJob = (id: number) => unwrap(api.POST('/api/instance/jobs/{id}/retry', { params: { path: { id } } }))
export const cancelJob = (id: number) => unwrap(api.POST('/api/instance/jobs/{id}/cancel', { params: { path: { id } } }))

/** Projects, environments and organisations whose data goes or is gone, newest first. */
export const deletionsQuery = queryOptions({
  queryKey: ['instance', 'deletions'],
  queryFn: async ({ signal }) => (await unwrap(api.GET('/api/instance/deletions', { signal }))).results,
  refetchInterval: 15_000,
})

/** Brings all of it back. The server refuses that once the data is being deleted. */
export const cancelDeletion = (id: number) =>
  unwrap(api.POST('/api/instance/deletions/{id}/cancel', { params: { path: { id } } }))
