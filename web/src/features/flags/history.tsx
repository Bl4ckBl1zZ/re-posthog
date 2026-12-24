import { useInfiniteQuery, useQueryClient } from '@tanstack/react-query'
import { RotateCcw } from 'lucide-react'
import { Fragment, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { request } from '@/api/request'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import type { Activity as Entry } from '@/features/discussion/api'
import { activityInAddress, ActivityRow } from '@/features/discussion/history'

import { type Activity, type ActivityPage, type FeatureFlag, flagKey, flagsKey, flagsPath, restoreVersion } from './api'
import { AskDialog } from './ask-dialog'

const LIMIT = 50
/** What going back to a version brings back. */
const RESTORABLE = ['filters', 'groups', 'multivariate', 'payloads', 'early_exit']

/** An entry of our own list, in the form that all histories are drawn from. */
function toEntry(entry: Activity, organizationId: string, teamId: number, flagId: number): Entry {
  const { user } = entry
  return {
    id: Number(entry.id),
    user: user && { uuid: String(user.id ?? user.email), name: user.first_name, email: user.email },
    // Scheduled changes have nobody.
    is_system: user === null,
    organization_id: organizationId,
    team_id: teamId,
    scope: 'FeatureFlag',
    item_id: entry.item_id ?? String(flagId),
    activity: entry.activity,
    detail: entry.detail,
    created_at: entry.created_at,
  }
}

/** Who changed what on this flag, with old and new values and the way back to a version. */
export function FlagHistory({ flag }: { flag: FeatureFlag }) {
  const teamId = useTeamId()
  const { organization } = useCurrentProject()
  const [target] = useState(activityInAddress)
  const [restoring, setRestoring] = useState<Activity | null>(null)
  const history = useInfiniteQuery({
    queryKey: [...flagKey(teamId, flag.id), 'history'],
    queryFn: ({ pageParam: page, signal }) =>
      request<ActivityPage>('GET', flagsPath(teamId, `${flag.id}/activity/`), { query: { limit: LIMIT, page }, signal }),
    initialPageParam: 1,
    getNextPageParam: ({ next }, pages) => (next === null ? null : pages.length + 1),
  })
  const rows = history.data?.pages.flatMap(({ results }) => results)
  if (history.error && !rows) return <ErrorState error={history.error} onRetry={() => void history.refetch()} />
  if (!rows) return <LoadingState label="Loading the activity…" />
  if (rows.length === 0) {
    return <EmptyState title="No activity yet">History shows changes to this feature flag. After somebody makes one, you see it here.</EmptyState>
  }
  const canRestore = ({ detail }: Activity) =>
    flag.can_edit &&
    !flag.deleted &&
    typeof detail.version === 'number' &&
    detail.version !== flag.version &&
    (detail.changes ?? []).some(({ field, after }) => RESTORABLE.includes(field) && after !== undefined)
  return (
    <section aria-label="Activity" className="flex flex-col gap-2">
      <p>
        Activity on <strong className="font-semibold">this feature flag</strong>
      </p>
      <ul aria-label="Activity" className="flex flex-col gap-px">
        {rows.map((entry) => (
          <Fragment key={entry.id}>
            <ActivityRow entry={toEntry(entry, organization.id, teamId, flag.id)} isTarget={Number(entry.id) === target} />
            {canRestore(entry) && (
              <li className="pb-2 pl-12">
                <Button
                  size="sm"
                  icon={<RotateCcw size={14} aria-hidden />}
                  aria-label={`Restore version ${entry.detail.version}`}
                  onClick={() => setRestoring(entry)}
                >
                  Restore this version
                </Button>
              </li>
            )}
          </Fragment>
        ))}
      </ul>
      <div className="flex min-h-10 flex-col items-center justify-center gap-2 py-3 text-muted">
        {history.isFetchNextPageError && <span className="text-danger">{history.error?.message}</span>}
        {history.hasNextPage ? (
          <Button loading={history.isFetchingNextPage} onClick={() => void history.fetchNextPage()}>
            Load more
          </Button>
        ) : (
          'No more results'
        )}
      </div>
      {restoring && <RestoreDialog flag={flag} version={restoring.detail.version ?? 0} onClose={() => setRestoring(null)} />}
    </section>
  )
}

function RestoreDialog({ flag, version, onClose }: { flag: FeatureFlag; version: number; onClose: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const restore = useMutation({
    mutationFn: () => restoreVersion(teamId, flag.id, version),
    onSuccess: async (next) => {
      queryClient.setQueryData(flagKey(teamId, flag.id), next)
      await queryClient.invalidateQueries({ queryKey: flagsKey(teamId) })
      toast.success(`Version ${version} is back`)
      onClose()
    },
  })
  return (
    <AskDialog
      open
      onClose={onClose}
      title={`Restore version ${version}?`}
      error={restore.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={restore.isPending} onClick={() => restore.mutate()}>
            Restore this version
          </Button>
        </>
      }
    >
      <p>
        Release conditions, variants and payloads of <code>{flag.key}</code> become what they were in version {version}. Its state,
        name and tags stay. The people get it at once{flag.active ? '' : ' when the flag is enabled'}, and this is a new entry in the
        history.
      </p>
    </AskDialog>
  )
}
