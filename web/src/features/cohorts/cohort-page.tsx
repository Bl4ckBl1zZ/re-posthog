import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams, useSearch } from '@tanstack/react-router'
import { Copy, Download, Ellipsis, RefreshCw, Trash2, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { personsExportUrl } from '@/features/persons/api'
import { download } from '@/lib/download'
import { formatNumber, plural } from '@/lib/format'
import { useEdits } from '@/lib/use-edits'

import {
  type Calculation,
  type Cohort,
  cohortQuery,
  copyAsStatic,
  historyQuery,
  type Member,
  MEMBERS_PER_PAGE,
  membersQuery,
  recalculateCohort,
  removeMember,
  updateCohort,
  type Uses,
  usageQuery,
} from './api'
import { type Groups, isReady, toGroups } from './criteria'
import { CriteriaEditor } from './criteria-editor'
import { CsvField, csvProblem } from './csv-field'
import { DeleteCohort } from './delete-cohort'

export function CohortPage() {
  const teamId = useTeamId()
  const { cohortId = '' } = useParams({ strict: false })
  const cohort = useQuery(cohortQuery(teamId, Number(cohortId)))
  if (cohort.data?.deleted) {
    return (
      <EmptyState isPage title="This cohort is deleted">
        <Link to="/project/$teamId/cohorts" params={{ teamId }} className="underline">
          All cohorts
        </Link>
      </EmptyState>
    )
  }
  if (cohort.data) return <Details key={`${teamId} ${cohort.data.id}`} cohort={cohort.data} />
  if (cohort.error) return <ErrorState isPage error={cohort.error} onRetry={() => void cohort.refetch()} />
  return <LoadingState />
}

function Details({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [deleting, setDeleting] = useState(false)
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['cohorts', teamId] })
  const recalculate = useMutation({
    mutationFn: () => recalculateCohort(teamId, cohort.id),
    onSuccess: async () => {
      toast.success('The cohort is calculated soon')
      await refresh()
    },
    onError: (error) => toast.error(error.message),
  })
  const copy = useMutation({
    mutationFn: () => copyAsStatic(teamId, cohort.id),
    onSuccess: async (made) => {
      await refresh()
      await navigate({ to: '/project/$teamId/cohorts/$cohortId', params: { teamId, cohortId: String(made.id) } })
    },
    onError: (error) => toast.error(error.message),
  })
  const unmatched = cohort.last_import_unmatched_count ?? 0
  return (
    <>
      <PageHeader
        title={cohort.name}
        back={
          <Link to="/project/$teamId/cohorts" params={{ teamId }} className="hover:underline">
            Cohorts
          </Link>
        }
        description={
          <span className="flex flex-wrap items-center gap-2">
            {cohort.is_static && <Badge>Static</Badge>}
            {cohort.count !== null && plural(cohort.count, 'person')}
            {cohort.is_calculating ? (
              <Badge tone="info">Calculating</Badge>
            ) : (
              cohort.last_calculation !== null && (
                <span>
                  calculated <TimeAgo value={cohort.last_calculation} />
                </span>
              )
            )}
          </span>
        }
        actions={
          <Menu align="end" trigger={<Button icon={<Ellipsis size={16} aria-hidden />}>More</Button>}>
            <MenuItem icon={<RefreshCw size={14} aria-hidden />} onSelect={() => recalculate.mutate()}>
              Calculate now
            </MenuItem>
            <MenuItem
              icon={<Download size={14} aria-hidden />}
              onSelect={() =>
                download(personsExportUrl(teamId, { filters: [{ type: 'cohort', key: 'id', value: cohort.id, operator: 'in' }] }))
              }
            >
              Export persons as CSV
            </MenuItem>
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => copy.mutate()}>
              Copy as a static cohort
            </MenuItem>
            <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting(true)}>
              Delete
            </MenuItem>
          </Menu>
        }
      />
      <div className="flex flex-col gap-4">
        {cohort.last_error_message !== null && (
          <Banner tone="danger">
            The last calculation failed: {cohort.last_error_message}
            {cohort.last_calculation !== null && ' The persons are those of the one before.'}
          </Banner>
        )}
        {cohort.warning !== null && <Banner tone="warning">{cohort.warning}</Banner>}
        {unmatched > 0 && (
          <Banner tone="warning">
            {formatNumber(unmatched)} of the {formatNumber(cohort.last_import_total_count ?? 0)} IDs in the last list
            belong to no person here.
          </Banner>
        )}
        <Settings cohort={cohort} />
        <Members cohort={cohort} />
        <Usage cohort={cohort} />
        <History cohort={cohort} />
      </div>
      <DeleteCohort
        cohort={deleting ? cohort : null}
        onClose={() => setDeleting(false)}
        onDeleted={() => void navigate({ to: '/project/$teamId/cohorts', params: { teamId } })}
      />
    </>
  )
}

interface Values {
  name: string
  description: string
  groups: Groups | null
}

function Settings({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const saved = toGroups(cohort.filters)
  const { values, changed, isDirty, edit, onSaved } = useEdits<Values>({
    name: cohort.name,
    description: cohort.description,
    groups: saved ?? null,
  })
  const [file, setFile] = useState<File | null>(null)
  // The box for a file cannot be emptied, only made anew.
  const [uploads, setUploads] = useState(0)
  const save = useMutation({
    mutationFn: async ({ sent: { groups, ...rest }, list }: { sent: Partial<Values>; list: File | null }) =>
      updateCohort(teamId, cohort.id, {
        ...rest,
        ...(groups && { filters: { ...cohort.filters, properties: groups } }),
        ...(list && { csv: await list.text() }),
      }),
    onSuccess: async (next, { sent, list }) => {
      queryClient.setQueryData(cohortQuery(teamId, cohort.id).queryKey, next)
      onSaved(sent)
      if (list) {
        setFile(null)
        setUploads((count) => count + 1)
      }
      toast.success('Cohort saved')
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId] })
    },
  })
  const tooLarge = csvProblem(file)
  const isBroken = !cohort.is_static && values.groups !== null && 'groups' in changed && !isReady(values.groups)
  return (
    <Panel title={cohort.is_static ? 'Settings' : 'Criteria'}>
      <Form error={save.error} onSubmit={() => save.mutate({ sent: changed, list: file })}>
        <div className="flex max-w-xl flex-col gap-4">
          <TextField
            label="Name"
            name="name"
            required
            maxLength={400}
            value={values.name}
            onValueChange={(name) => edit({ name })}
          />
          <Field label="Description" name="description">
            <TextArea
              rows={2}
              value={values.description}
              onChange={(event) => edit({ description: event.currentTarget.value })}
            />
          </Field>
          {cohort.is_static && <CsvField key={uploads} onChange={setFile} error={tooLarge} />}
        </div>
        {!cohort.is_static &&
          (values.groups ? (
            <CriteriaEditor
              teamId={teamId}
              cohortId={cohort.id}
              groups={values.groups}
              onChange={(groups) => edit({ groups })}
            />
          ) : (
            <div className="flex flex-col gap-2">
              <Banner>These criteria were made with the API and can only be changed there.</Banner>
              <CodeBlock code={JSON.stringify(cohort.filters.properties, null, 2)} />
            </div>
          ))}
        <div>
          <Button
            type="submit"
            variant="primary"
            loading={save.isPending}
            disabled={(!isDirty && !file) || isBroken || tooLarge !== undefined}
          >
            {file ? 'Save and add persons' : 'Save changes'}
          </Button>
        </div>
      </Form>
      <UnsavedGuard when={isDirty} />
    </Panel>
  )
}

function Members({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { page: asked } = useSearch({ from: '/signed-in/project/$teamId/cohorts/$cohortId' })
  const page = Math.max(1, Math.floor(asked ?? 1))
  const members = useQuery(membersQuery(teamId, cohort.id, page, cohort.last_calculation))
  const remove = useMutation({
    mutationFn: (person: string) => removeMember(teamId, cohort.id, person),
    onSuccess: async () => {
      toast.success('Person removed')
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId] })
    },
    onError: (error) => toast.error(error.message),
  })
  const columns: Column<Member>[] = [
    { id: 'name', header: 'Person', cell: (member) => <span className="wrap-anywhere">{member.name}</span> },
    {
      id: 'distinct_ids',
      header: 'Distinct ID',
      belowOnPhone: true,
      cell: (member) => <span className="font-mono text-xs wrap-anywhere">{member.distinct_ids[0] ?? '–'}</span>,
    },
    {
      id: 'created_at',
      header: 'First seen',
      belowOnPhone: true,
      cell: (member) => <TimeAgo value={member.created_at} />,
    },
  ]
  if (cohort.is_static) {
    columns.push({
      id: 'remove',
      header: 'Remove',
      hideHeader: true,
      align: 'right',
      width: '3rem',
      cell: (member) => (
        <IconButton
          label={`Remove ${member.name}`}
          icon={<X size={14} aria-hidden />}
          onClick={() => remove.mutate(member.id)}
        />
      ),
    })
  }
  const pages = Math.ceil((members.data?.count ?? 0) / MEMBERS_PER_PAGE)
  const go = (next: number) =>
    void navigate({
      to: '/project/$teamId/cohorts/$cohortId',
      params: { teamId, cohortId: String(cohort.id) },
      search: { page: next === 1 ? undefined : next },
    })
  return (
    <Panel title="Persons" flush>
      <DataTable
        label="Persons"
        columns={columns}
        rows={members.data?.results}
        rowKey={(member) => member.id}
        error={members.error}
        onRetry={() => void members.refetch()}
        empty={
          <EmptyState title="Nobody is in it">
            {cohort.is_calculating || (cohort.last_calculation === null && !cohort.is_static)
              ? 'The cohort is still being calculated.'
              : 'No person matches at the moment.'}
          </EmptyState>
        }
      />
      {pages > 1 && (
        <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-2">
          <span className="text-muted">
            Page {formatNumber(page)} of {formatNumber(pages)}
          </span>
          <Button size="sm" disabled={page <= 1} onClick={() => go(page - 1)}>
            Previous
          </Button>
          <Button size="sm" disabled={page >= pages} onClick={() => go(page + 1)}>
            Next
          </Button>
        </div>
      )}
    </Panel>
  )
}

const historyColumns: Column<Calculation>[] = [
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

function History({ cohort }: { cohort: Cohort }) {
  const teamId = useTeamId()
  const history = useQuery(historyQuery(teamId, cohort.id, cohort.last_calculation, cohort.errors_calculating))
  return (
    <Panel title="Last calculations" flush>
      <DataTable
        label="Last calculations"
        columns={historyColumns}
        rows={history.data?.results}
        rowKey={(row) => row.id}
        error={history.error}
        onRetry={() => void history.refetch()}
        empty={<EmptyState title="Not calculated yet" />}
      />
    </Panel>
  )
}

function Usage({ cohort }: { cohort: Cohort }) {
  const usage = useQuery(usageQuery(useTeamId(), cohort.id))
  if (usage.error) {
    return (
      <Panel title="Used in">
        <ErrorState error={usage.error} onRetry={() => void usage.refetch()} />
      </Panel>
    )
  }
  if (!usage.data) return null
  const kinds: [string, Uses][] = [
    ['Feature flags', usage.data.feature_flags],
    ['Insights', usage.data.insights],
    ['Cohorts', usage.data.cohorts],
    ['Filters for internal users', usage.data.test_account_filters],
  ]
  const used = kinds.filter(([, { total }]) => total > 0)
  return (
    <Panel title="Used in">
      {used.length === 0 ? (
        <p className="text-muted">Nothing uses this cohort.</p>
      ) : (
        <dl className="grid gap-x-6 gap-y-2 sm:grid-cols-[auto_1fr]">
          {used.map(([kind, { results, total }]) => (
            <div key={kind} className="contents">
              <dt className="text-muted">{kind}</dt>
              <dd className="wrap-anywhere">
                {results.map(({ name }) => name || 'Unnamed').join(', ')}
                {total > results.length && ` and ${formatNumber(total - results.length)} more`}
              </dd>
            </div>
          ))}
        </dl>
      )}
    </Panel>
  )
}
