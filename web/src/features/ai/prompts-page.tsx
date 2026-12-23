import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, linkOptions, useNavigate } from '@tanstack/react-router'
import { MessageSquareCode, Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'

import { createPrompt, type Prompt, promptsQuery } from './api'

export function PromptsPage() {
  const { team } = useCurrentProject()
  const prompts = useQuery(promptsQuery(team.id))
  const [creating, setCreating] = useState(false)
  const add = (
    <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
      New prompt
    </Button>
  )
  const columns: Column<Prompt>[] = [
    { id: 'name', header: 'Name', cell: (row) => <span className="font-medium wrap-anywhere">{row.name}</span>, sortValue: (row) => row.name },
    { id: 'version', header: 'Version', align: 'right', cell: (row) => row.version, sortValue: (row) => row.version },
    {
      id: 'labels',
      header: 'Labels',
      belowOnPhone: true,
      cell: (row) => (
        <span className="flex flex-wrap gap-1">
          {row.labels.map((label) => (
            <Badge key={label}>{label}</Badge>
          ))}
        </span>
      ),
    },
    { id: 'by', header: 'Published by', belowOnPhone: true, cell: (row) => row.created_by?.first_name || row.created_by?.email },
    { id: 'at', header: 'Published', belowOnPhone: true, cell: (row) => <TimeAgo value={row.created_at} />, sortValue: (row) => row.created_at },
  ]
  return (
    <>
      <PageHeader
        title="Prompts"
        back={
          <Link to="/project/$teamId/ai" params={{ teamId: team.id }} className="hover:underline">
            AI observability
          </Link>
        }
        description="Keep prompts here and let your app fetch them, so that they change without a release."
        actions={add}
      />
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Prompts"
          columns={columns}
          rows={prompts.data?.results}
          rowKey={(row) => row.id}
          error={prompts.error}
          onRetry={() => void prompts.refetch()}
          rowLink={(row) => linkOptions({ to: '/project/$teamId/ai/prompts/$name', params: { teamId: team.id, name: row.name } })}
          empty={
            <EmptyState icon={<MessageSquareCode size={20} aria-hidden />} title="No prompts yet">
              Every change becomes a version, and labels such as production say which one your app gets.
            </EmptyState>
          }
        />
      </div>
      <Dialog open={creating} onOpenChange={setCreating} title="New prompt">
        <NewPrompt teamId={team.id} onCancel={() => setCreating(false)} />
      </Dialog>
    </>
  )
}

function NewPrompt({ teamId, onCancel }: { teamId: number; onCancel: () => void }) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const create = useMutation({
    mutationFn: (body: { name: string; prompt: string }) => createPrompt(teamId, body),
    onSuccess: async ({ name }) => {
      await queryClient.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
      await navigate({ to: '/project/$teamId/ai/prompts/$name', params: { teamId, name } })
    },
  })
  return (
    <Form<{ name: string; prompt: string }> onSubmit={create.mutate} error={create.error}>
      <TextField label="Name" name="name" required hint="Letters, digits, - and _. Your app asks for it." autoComplete="off" />
      <Field label="Prompt" name="prompt">
        <TextArea required mono rows={8} />
      </Field>
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" loading={create.isPending}>
          Create prompt
        </Button>
      </DialogActions>
    </Form>
  )
}
