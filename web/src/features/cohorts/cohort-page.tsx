import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate, useParams } from '@tanstack/react-router'
import { Boxes, CirclePlay, Copy, Folder, History as HistoryIcon, LoaderCircle, RefreshCw, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { FolderOf, MoveToFolder } from '@/app/folders'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { authorName } from '@/features/definitions/api'
import { Divider, Section, TableBox } from '@/features/definitions/section'
import { useSaveKey } from '@/features/definitions/use-save-key'
import { History } from '@/features/discussion'
import { formatNumber } from '@/lib/format'
import { useEdits } from '@/lib/use-edits'

import { AddPersons } from './add-persons'
import { type Calculation, type Cohort, cohortQuery, historyQuery, recalculateCohort, updateCohort, usageQuery } from './api'
import { type Groups, isReady, toGroups } from './criteria'
import { CriteriaEditor } from './criteria-editor'
import { DeleteCohort } from './delete-cohort'
import { recordingsOf } from './links'
import { TestAccountsSwitch } from './new-cohort-page'
import { CohortPersons } from './persons-table'
import { useDuplicate } from './use-duplicate'
import { UsedIn } from './used-in'

const route = getRouteApi('/signed-in/project/$teamId/cohorts/$cohortId')

const Back = () => (
  <BackLink to="/project/$teamId/cohorts" memoryKey="cohorts">
    Cohorts
  </BackLink>
)

export function CohortPage() {
  const teamId = useTeamId()
  const { cohortId = '' } = useParams({ strict: false })
  const cohort = useQuery(cohortQuery(teamId, Number(cohortId)))
  if (cohort.data?.deleted) return <Deleted cohort={cohort.data} />
  if (cohort.data) return <Details key={`${teamId} ${cohort.data.id}`} cohort={cohort.data} />
  if (cohort.error) return <ErrorState isPage error={cohort.error} onRetry={() => void cohort.refetch()} />
  return <LoadingState />
}

function Deleted({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const restore = useMutation({
    mutationFn: () => updateCohort(teamId, cohort.id, { deleted: false }),
    onSuccess: async (next) => {
      client.setQueryData(cohortQuery(teamId, cohort.id).queryKey, next)
      await client.invalidateQueries({ queryKey: ['cohorts', teamId] })
    },
    onError: (error) => toast.error('The cohort was not restored', error.message),
  })
  return (
    <>
      <SceneHeader name={cohort.name} canEdit={false} icon={<Boxes size={20} aria-hidden />} back={<Back />} />
      <Banner tone="warning">
        <span className="flex flex-wrap items-center gap-3">
          This cohort is deleted.
          <Button size="sm" loading={restore.isPending} onClick={() => restore.mutate()}>
            Restore
          </Button>
        </span>
      </Banner>
    </>
  )
}

interface Values {
  name: string
  description: string
  groups: Groups | null
  withoutTests: boolean
}

function Details({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const { tab = 'overview' } = route.useSearch()
  const setSearch = route.useNavigate()
  const navigate = useNavigate()
  const client = useQueryClient()
  const { id, is_static: isStatic } = cohort
  const [isDeleting, setDeleting] = useState(false)
  const [isMoving, setMoving] = useState(false)
  useRecent('cohort', String(id), cohort.name)
  const { values, changed, isDirty, edit, onSaved } = useEdits<Values>({
    name: cohort.name,
    description: cohort.description,
    groups: toGroups(cohort.filters) ?? null,
    withoutTests: cohort.filters.filterTestAccounts === true,
  })
  const show = async (next: Cohort) => {
    client.setQueryData(cohortQuery(teamId, id).queryKey, next)
    await client.invalidateQueries({ queryKey: ['cohorts', teamId] })
  }
  const saving = useMutation({
    mutationFn: ({ groups, withoutTests, ...rest }: Partial<Values>) => {
      const hasFilters = groups || withoutTests !== undefined
      return updateCohort(teamId, id, {
        ...rest,
        ...(hasFilters && {
          filters: {
            ...cohort.filters,
            ...(groups && { properties: groups }),
            ...(withoutTests !== undefined && { filterTestAccounts: withoutTests }),
          },
        }),
      })
    },
    onSuccess: async (next, sent) => {
      onSaved(sent)
      toast.success('Cohort saved')
      await show(next)
    },
  })
  const recalculate = useMutation({
    mutationFn: () => recalculateCohort(teamId, id),
    onSuccess: async (next) => {
      toast.success('The cohort is calculated soon')
      await show(next)
    },
    onError: (error) => toast.error(error.message),
  })
  const duplicate = useDuplicate()
  const isBroken = 'groups' in changed && (values.groups === null || !isReady(values.groups))
  const canSave = isDirty && !isBroken && !saving.isPending
  const save = () => {
    if (canSave) saving.mutate(changed)
  }
  useSaveKey(save)
  const openTab = (next: 'overview' | 'history') =>
    void setSearch({ search: { tab: next === 'history' ? next : undefined }, replace: true })
  return (
    <>
      <SceneHeader
        name={values.name}
        onRename={(name) => Promise.resolve(edit({ name }))}
        description={values.description}
        onDescribe={(description) => Promise.resolve(edit({ description }))}
        icon={<Boxes size={20} aria-hidden />}
        back={<Back />}
        suffix={
          <Tooltip
            content={
              isStatic ? 'The list is fixed. It only changes when somebody adds or removes persons.' : 'The list follows the criteria, and is calculated again and again.'
            }
          >
            <span tabIndex={0} className="shrink-0 rounded-sm">
              <Badge>{isStatic ? 'Static' : 'Dynamic'}</Badge>
            </span>
          </Tooltip>
        }
        actions={
          <>
            <StarButton type="cohort" ref={String(id)} name={cohort.name} href={`/project/${teamId}/cohorts/${id}`} />
            {isStatic && <AddPersons cohort={cohort} />}
            <Button size="sm" variant="primary" loading={saving.isPending} disabled={!canSave} onClick={save}>
              Save
            </Button>
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Details">
          <p className="px-1.5 text-muted">
            Created <TimeAgo value={cohort.created_at} />
            {cohort.created_by && ` by ${authorName(cohort.created_by)}`}
          </p>
          <FolderOf type="cohort" ref={String(id)} name={cohort.name} href={`/project/${teamId}/cohorts/${id}`} />
          <ScenePanelAction icon={<Folder size={16} aria-hidden />} label="Move to another folder" onClick={() => setMoving(true)} />
        </ScenePanelSection>
        <ScenePanelSection>
          <LinkButton
            variant="ghost"
            size="sm"
            icon={<CirclePlay size={16} aria-hidden />}
            to="/project/$teamId/replay"
            params={{ teamId }}
            search={recordingsOf(id)}
          >
            View session recordings
          </LinkButton>
          <ScenePanelAction
            icon={<Copy size={16} aria-hidden />}
            label="Duplicate as dynamic cohort"
            {...(isStatic && { disabledReason: 'Cohort must be dynamic to duplicate' })}
            onClick={() => duplicate.mutate({ cohort, as: 'dynamic' })}
          />
          <ScenePanelAction
            icon={<Copy size={16} aria-hidden />}
            label="Duplicate as static cohort"
            {...(cohort.is_calculating && { disabledReason: 'Cohort is still calculating' })}
            onClick={() => duplicate.mutate({ cohort, as: 'static' })}
          />
          {!isStatic && (
            <ScenePanelAction icon={<RefreshCw size={16} aria-hidden />} label="Calculate now" onClick={() => recalculate.mutate()} />
          )}
          <ScenePanelAction icon={<HistoryIcon size={16} aria-hidden />} label="Calculation history" onClick={() => openTab('history')} />
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction danger icon={<Trash2 size={16} aria-hidden />} label="Delete" onClick={() => setDeleting(true)} />
        </ScenePanelSection>
      </ScenePanel>
      <Tabs
        label="Cohort"
        value={tab}
        onChange={openTab}
        tabs={[
          {
            value: 'overview',
            label: 'Overview',
            content: (
              <>
                <Notes cohort={cohort} onRetry={() => recalculate.mutate()} isRetrying={recalculate.isPending} />
                {saving.error && (
                  <div className="mb-4">
                    <Banner tone="danger">{saving.error.message}</Banner>
                  </div>
                )}
                <Facts cohort={cohort} />
                <Criteria cohort={cohort} values={values} edit={edit} />
                <Divider />
                <CohortPersons cohort={cohort} />
              </>
            ),
          },
          {
            value: 'history',
            label: 'History',
            content: (
              <>
                <Calculations cohort={cohort} />
                <Divider />
                <Section title="Changes" description="Who changed what in this cohort.">
                  <History scope="Cohort" itemId={String(id)} />
                </Section>
              </>
            ),
          },
        ]}
      />
      <MoveToFolder type="cohort" ref={String(id)} open={isMoving} onClose={() => setMoving(false)} />
      <DeleteCohort
        cohort={isDeleting ? cohort : null}
        onClose={() => setDeleting(false)}
        onDeleted={() => void navigate({ to: '/project/$teamId/cohorts', params: { teamId }, ignoreBlocker: true })}
      />
      <UnsavedGuard when={isDirty} />
    </>
  )
}

/** What people have to know about the numbers. */
function Notes({ cohort, onRetry, isRetrying }: { cohort: Cohort; onRetry: () => void; isRetrying: boolean }) {
  const unmatched = cohort.last_import_unmatched_count ?? 0
  return (
    <div className="flex flex-col gap-3 not-empty:mb-4">
      {cohort.is_calculating && (
        <Banner>
          {cohort.last_calculation === null
            ? 'This cohort is being calculated for the first time.'
            : 'This cohort is recalculating. Until it is done, you see the persons of the calculation before.'}
        </Banner>
      )}
      {cohort.last_error_message !== null && !cohort.is_calculating && (
        <Banner tone="danger">
          <span className="flex flex-wrap items-center gap-3">
            <span>
              The last calculation failed: {cohort.last_error_message}
              {cohort.last_calculation !== null && ' The persons are those of the one before.'}
            </span>
            <Button size="sm" loading={isRetrying} onClick={onRetry}>
              Retry
            </Button>
          </span>
        </Banner>
      )}
      {cohort.warning !== null && <Banner tone="warning">{cohort.warning}</Banner>}
      {unmatched > 0 && (
        <Banner tone="warning">
          {formatNumber(unmatched)} of the {formatNumber(cohort.last_import_total_count ?? 0)} IDs in the last list belong to no person here.
        </Banner>
      )}
    </div>
  )
}

function Facts({ cohort }: { cohort: Cohort }) {
  const usage = useQuery(usageQuery(useTeamId(), cohort.id))
  return (
    <div className="flex flex-col gap-2">
      {!cohort.is_static && (
        <div className="flex items-center gap-2">
          <strong>Last calculated:</strong>
          {cohort.is_calculating ? (
            <span className="flex items-center gap-1.5 text-muted">
              <LoaderCircle size={14} className="animate-spin" aria-hidden />
              In progress…
            </span>
          ) : cohort.last_calculation === null ? (
            <span className="text-muted">Not yet calculated</span>
          ) : (
            <TimeAgo value={cohort.last_calculation} />
          )}
        </div>
      )}
      {usage.data && <UsedIn usage={usage.data} />}
      {usage.error && <ErrorState error={usage.error} onRetry={() => void usage.refetch()} />}
    </div>
  )
}

interface CriteriaProps {
  cohort: Cohort
  values: Values
  edit: (change: Partial<Values>) => void
}

function Criteria({ cohort, values, edit }: CriteriaProps) {
  const teamId = useTeamId()
  const { groups, withoutTests } = values
  // A list from a file or a query has none.
  if (cohort.is_static && groups?.values.length === 0) return null
  if (cohort.is_static && cohort.filters.properties === undefined) return null
  return (
    <>
      <Divider />
      {cohort.is_static && (
        <div className="mb-4">
          <Banner>
            This static cohort was snapshotted from criteria at creation time. Editing these criteria is not supported. Create a new cohort to use
            different criteria.
          </Banner>
        </div>
      )}
      {groups ? (
        <CriteriaEditor
          teamId={teamId}
          cohortId={cohort.id}
          groups={groups}
          isReadOnly={cohort.is_static}
          onChange={(next) => edit({ groups: next })}
          aside={<TestAccountsSwitch checked={withoutTests} onChange={(next) => edit({ withoutTests: next })} />}
        />
      ) : (
        <div className="flex flex-col gap-2">
          {!cohort.is_static && <Banner>These criteria were made with the API and can only be changed there.</Banner>}
          <CodeBlock code={JSON.stringify(cohort.filters.properties, null, 2)} />
        </div>
      )}
    </>
  )
}

const calculationColumns: Column<Calculation>[] = [
  { id: 'finished_at', header: 'Calculated', cell: (row) => <TimeAgo value={row.finished_at} /> },
  {
    id: 'count',
    header: 'Persons',
    cell: (row) => (row.count === null ? (row.error_message ?? 'Failed') : formatNumber(row.count)),
  },
  {
    id: 'duration_ms',
    header: 'Took',
    align: 'right',
    belowOnPhone: true,
    cell: (row) => `${formatNumber(Math.round(row.duration_ms / 100) / 10)} s`,
  },
]

function Calculations({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const history = useQuery(historyQuery(teamId, cohort.id, cohort.last_calculation, cohort.errors_calculating))
  return (
    <Section title="Last calculations">
      <TableBox>
        <DataTable
          label="Last calculations"
          columns={calculationColumns}
          rows={history.data?.results}
          rowKey={(row) => row.id}
          error={history.error}
          onRetry={() => void history.refetch()}
          empty={<EmptyState title="Not calculated yet" />}
        />
      </TableBox>
    </Section>
  )
}
