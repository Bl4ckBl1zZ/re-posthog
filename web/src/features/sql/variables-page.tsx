import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ChevronLeft, ChevronRight, Pencil, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton, LinkButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Input } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'

import { type Variable, variablesQuery, variableUsesQuery } from './api'
import { DeleteVariable, useVariableForm, VariableDialog, VariableFields } from './variable-form'

const PAGE = 25
const LIST = '/project/$teamId/data-management/variables'

const write = (value: unknown): string => {
  if (value === null || value === undefined || value === '' || (Array.isArray(value) && value.length === 0)) return '—'
  return Array.isArray(value) ? value.map(write).join(', ') : typeof value === 'string' ? value : JSON.stringify(value)
}

const listRoute = getRouteApi('/signed-in/project/$teamId/data-management/variables')

/** All variables of the project. */
export function VariablesPage() {
  const teamId = useTeamId()
  const { new: isNew } = listRoute.useSearch()
  const navigate = listRoute.useNavigate()
  const { data, error, refetch } = useQuery(variablesQuery(teamId))
  const [search, setSearch] = useState('')
  const [page, setPage] = useState(0)
  const [deleted, setDeleted] = useState<Variable | null>(null)
  const wanted = search.trim().toLowerCase()
  const found = data?.filter(({ name, code_name }) => `${name} ${code_name}`.toLowerCase().includes(wanted)).toSorted((a, b) => a.name.localeCompare(b.name))
  const last = Math.max(0, Math.ceil((found?.length ?? 0) / PAGE) - 1)
  const current = Math.min(page, last)
  return (
    <>
      <PageHeader
        title="SQL variables"
        description="Create reusable variables for your SQL queries. Use variables to parameterize your queries and make them dynamic."
        actions={
          <LinkButton variant="primary" to="/project/$teamId/data-management/variables/$id" params={{ teamId, id: 'new' }}>
            New variable
          </LinkButton>
        }
      />
      <div className="mb-3 w-60">
        <Input
          type="search"
          aria-label="Search variables"
          placeholder="Search variables..."
          value={search}
          onValueChange={(next) => {
            setSearch(next)
            setPage(0)
          }}
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="SQL variables"
          rows={found?.slice(current * PAGE, (current + 1) * PAGE)}
          rowKey={({ id }) => id}
          error={error}
          onRetry={() => void refetch()}
          empty={<EmptyState title={wanted === '' ? 'No variables yet' : 'No matching variables'}>{wanted === '' ? 'Create your first variable to get started.' : 'Try another search.'}</EmptyState>}
          columns={[
            {
              id: 'name',
              header: 'Name',
              cell: ({ id, name }) => (
                <Link to="/project/$teamId/data-management/variables/$id" params={{ teamId, id }} className="font-medium hover:text-accent">
                  {name}
                </Link>
              ),
            },
            {
              id: 'code_name',
              header: 'Code name',
              cell: ({ name, code_name }) => (
                <span className="flex items-center gap-1">
                  <code className="rounded-sm bg-sunken px-1 py-0.5 text-xs">{`{variables.${code_name}}`}</code>
                  <CopyButton text={`{variables.${code_name}}`} label={`Copy code of ${name}`} />
                </span>
              ),
            },
            { id: 'type', header: 'Type', cell: ({ type }) => <span className="rounded-sm bg-sunken px-1 py-0.5 text-xs">{type}</span> },
            { id: 'default', header: 'Default value', cell: ({ default_value }) => <span className="wrap-anywhere">{write(default_value)}</span> },
            {
              id: 'actions',
              header: 'Actions',
              hideHeader: true,
              align: 'right',
              cell: (variable) => (
                <span className="flex justify-end gap-1">
                  <LinkButton size="sm" variant="ghost" aria-label={`Edit ${variable.name}`} title="Edit" to="/project/$teamId/data-management/variables/$id" params={{ teamId, id: variable.id }} icon={<Pencil size={14} aria-hidden />} />
                  <IconButton size="sm" label={`Delete ${variable.name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleted(variable)} />
                </span>
              ),
            },
          ]}
        />
        {found && last > 0 && (
          <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-2 text-muted">
            {`${current * PAGE + 1}-${Math.min((current + 1) * PAGE, found.length)} of ${found.length} variables`}
            <IconButton size="sm" label="Previous page" disabled={current === 0} icon={<ChevronLeft size={14} aria-hidden />} onClick={() => setPage(current - 1)} />
            <IconButton size="sm" label="Next page" disabled={current === last} icon={<ChevronRight size={14} aria-hidden />} onClick={() => setPage(current + 1)} />
          </div>
        )}
      </div>
      {isNew && <VariableDialog teamId={teamId} onClose={() => void navigate({ search: {}, replace: true })} />}
      {deleted && <DeleteVariable teamId={teamId} variable={deleted} onClose={() => setDeleted(null)} />}
    </>
  )
}

const route = getRouteApi('/signed-in/project/$teamId/data-management/variables/$id')

/** One variable, or a new one at the address `new`. */
export function VariablePage() {
  const teamId = useTeamId()
  const { id } = route.useParams()
  const { data, error, refetch } = useQuery(variablesQuery(teamId))
  if (error && !data) return <ErrorState isPage error={error} onRetry={() => void refetch()} />
  if (!data) return <LoadingState />
  const variable = data.find((one) => one.id === id)
  if (id !== 'new' && !variable) {
    return (
      <EmptyState
        isPage
        title="Variable not found"
        action={
          <LinkButton to={LIST} params={{ teamId }}>
            SQL variables
          </LinkButton>
        }
      >
        It may have been deleted.
      </EmptyState>
    )
  }
  return <Editor key={id} teamId={teamId} variable={variable} />
}

function Editor({ teamId, variable }: { teamId: number; variable: Variable | undefined }) {
  const navigate = route.useNavigate()
  const state = useVariableForm(teamId, variable, ({ id }) => {
    if (!variable) void navigate({ to: '/project/$teamId/data-management/variables/$id', params: { teamId, id }, replace: true })
  })
  const title = variable?.name ?? 'New variable'
  return (
    <Form<object> error={state.save.error} onSubmit={() => state.save.mutate()}>
      <div>
        <PageHeader
          title={title}
          back={
            <Link to={LIST} params={{ teamId }} className="hover:text-text">
              SQL variables
            </Link>
          }
          actions={
            <>
              {state.isChanged && (
                <Button onClick={state.discard} disabled={state.save.isPending}>
                  Discard changes
                </Button>
              )}
              <Button type="submit" variant="primary" loading={state.save.isPending} disabled={!state.isChanged} title={state.isChanged ? undefined : `No changes to ${variable ? 'save' : 'create'}`}>
                Save
              </Button>
            </>
          }
        />
        <div className="flex max-w-xl flex-col gap-4">
          <VariableFields state={state} />
        </div>
      </div>
      {variable && <Uses teamId={teamId} variable={variable} />}
    </Form>
  )
}

function Uses({ teamId, variable }: { teamId: number; variable: Variable }) {
  const { data, error, refetch } = useQuery(variableUsesQuery(teamId, variable.id))
  return (
    <Panel flush title="Insights using this variable">
      <DataTable
        label="Insights using this variable"
        rows={data}
        rowKey={({ id }) => id}
        error={error}
        onRetry={() => void refetch()}
        empty={<EmptyState title="No insights use this variable" />}
        columns={[
          {
            id: 'name',
            header: 'Name',
            cell: ({ name, short_id }) => (
              <Link to="/project/$teamId/insights/$shortId" params={{ teamId, shortId: short_id }} className="font-medium hover:text-accent">
                {name || 'Untitled insight'}
              </Link>
            ),
          },
          { id: 'created', header: 'Created', cell: ({ created_at }) => <TimeAgo value={created_at} /> },
          { id: 'modified', header: 'Last modified', cell: ({ last_modified_at }) => <TimeAgo value={last_modified_at} /> },
          { id: 'viewed', header: 'Last viewed', cell: ({ last_viewed_at }) => (last_viewed_at ? <TimeAgo value={last_viewed_at} /> : '—') },
        ]}
      />
    </Panel>
  )
}
