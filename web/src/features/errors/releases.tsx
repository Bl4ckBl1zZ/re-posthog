import { useInfiniteQuery } from '@tanstack/react-query'
import { Package } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'

import { type Release, releasesQuery } from './api'
import { SectionHead } from './section-head'

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

/** The page of a commit, from an address as git has it. Only for hosts where the form is known. */
export function commitUrl(remote: unknown, commit: unknown): string | undefined {
  const [from, id] = [text(remote), text(commit)]
  if (from === undefined || id === undefined || !/^[0-9a-f]{7,64}$/i.test(id)) return undefined
  const found = /^(?:https?:\/\/(?:[^@/]+@)?|(?:ssh:\/\/)?git@)(github\.com|gitlab\.com|bitbucket\.org)[/:]([\w.-]+?(?:\/[\w.-]+?)+?)(?:\.git)?\/?$/.exec(from)
  if (!found) return undefined
  const [, host, path] = found
  return `https://${host}/${path}/${host === 'gitlab.com' ? '-/commit' : host === 'bitbucket.org' ? 'commits' : 'commit'}/${id}`
}

const NONE = <span className="text-muted">–</span>

const COLUMNS: Column<Release>[] = [
  { id: 'version', header: 'Version', cell: ({ version }) => <span className="font-medium wrap-anywhere">{version}</span> },
  { id: 'project', header: 'Project', belowOnPhone: true, cell: ({ project }) => project || NONE },
  {
    id: 'commit',
    header: 'Commit',
    belowOnPhone: true,
    cell: ({ metadata }) => {
      const id = text(metadata?.git?.commit_id)
      if (id === undefined) return NONE
      const url = commitUrl(metadata?.git?.remote_url, id)
      const short = <code className="font-mono text-xs">{id.slice(0, 7)}</code>
      return url === undefined ? (
        <span title={id}>{short}</span>
      ) : (
        <a href={url} target="_blank" rel="noreferrer noopener" title={id} className="rounded-sm text-accent hover:underline">
          {short}
        </a>
      )
    },
  },
  { id: 'branch', header: 'Branch', belowOnPhone: true, cell: ({ metadata }) => text(metadata?.git?.branch) ?? NONE },
  { id: 'repository', header: 'Repository', belowOnPhone: true, cell: ({ metadata }) => text(metadata?.git?.repo_name) ?? NONE },
  { id: 'created', header: 'Created', cell: ({ created_at }) => <TimeAgo value={created_at} /> },
]

export function Releases() {
  const { team } = useCurrentProject()
  const list = useInfiniteQuery(releasesQuery(team.id))
  return (
    <>
      <SectionHead title="Releases">Versions of your apps, as the upload of source maps has sent them.</SectionHead>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Releases"
          columns={COLUMNS}
          rows={list.data?.pages.flatMap(({ results }) => results)}
          rowKey={({ id }) => id}
          error={list.isFetchNextPageError ? null : list.error}
          onRetry={() => void list.refetch()}
          more={{
            hasMore: list.hasNextPage,
            isLoading: list.isFetchingNextPage,
            error: list.isFetchNextPageError ? list.error : null,
            load: () => void list.fetchNextPage(),
          }}
          empty={
            <EmptyState icon={<Package size={20} aria-hidden />} title="No releases yet">
              Upload source maps with <code>posthog-cli</code> from a git repository, and each build is listed here.
            </EmptyState>
          }
        />
      </div>
    </>
  )
}
