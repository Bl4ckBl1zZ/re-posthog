import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, Pencil, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { RadioGroup } from '@/components/radio-group'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { DataTable } from '@/components/table'
import { useProjectTags } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import {
  copyTemplate,
  type Dashboard,
  type DashboardTemplate,
  deleteTemplate,
  eventNodes,
  saveTemplate,
  type TemplateDraft,
  type TemplateScope,
  type TemplateVariable,
  templatesQuery,
  updateTemplate,
} from './api'
import { eventsFor, useCreate } from './new-dashboard'

const SCOPES: Record<TemplateScope, string> = { team: 'This project', organization: 'Organisation', global: 'Ready-made' }

/** The other projects of the organisation, by the id of their environment. */
export function useOtherProjects(): { value: string; label: string }[] {
  const { organization, team } = useCurrentProject()
  return organization.teams
    .filter(({ id }) => id !== team.id)
    .map(({ id, name, project_id }) => {
      const of = organization.projects.find((one) => one.id === project_id)
      // Several environments of one project have names of their own.
      const isOnly = organization.teams.filter((other) => other.project_id === project_id).length === 1
      return { value: String(id), label: isOnly || of === undefined ? (of?.name ?? name) : `${of.name} · ${name}` }
    })
}

/** `Signed up` becomes `SIGNED_UP`, and a second one `SIGNED_UP_2`. */
function idsFor(names: readonly string[]): string[] {
  const used = new Map<string, number>()
  return names.map((name) => {
    const id = name.toUpperCase().replace(/[^A-Z0-9]+/g, '_').replace(/^_|_$/g, '') || 'EVENT'
    const count = (used.get(id) ?? 0) + 1
    used.set(id, count)
    return count === 1 ? id : `${id}_${count}`
  })
}

/** An event of the dashboard that whoever uses the template can replace. */
export function variablesOf(dashboard: Pick<Dashboard, 'tiles'>): TemplateVariable[] {
  const nodes = eventNodes(dashboard)
  const ids = idsFor(nodes.map(({ event }) => event ?? ''))
  return nodes.map((node, index) => ({
    id: ids[index]!,
    name: typeof node.custom_name === 'string' && node.custom_name !== '' ? node.custom_name : (node.event ?? ''),
    description: typeof node.math === 'string' && node.math !== 'total' ? `Counted by ${node.math.replaceAll('_', ' ')}.` : '',
    default: node,
  }))
}

interface TemplateFormProps {
  title: string
  first: Omit<TemplateDraft, 'variables'>
  /** Those that can be asked for. All are, until somebody unticks them. */
  variables: readonly TemplateVariable[]
  asked: readonly string[]
  pending: boolean
  error: Error | null
  saveLabel: string
  onSave: (draft: TemplateDraft) => void
  onClose: () => void
}

function TemplateForm({ title, first, variables, asked: usual, pending, error, saveLabel, onSave, onClose }: TemplateFormProps) {
  const teamId = useTeamId()
  const [tags, setTags] = useState(first.tags)
  const [scope, setScope] = useState(first.scope)
  const [asked, setAsked] = useState<readonly string[]>(usual)
  const known = useProjectTags(teamId)
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={title}>
      <Form<{ template_name: string; dashboard_description: string }>
        error={error}
        onSubmit={({ template_name, dashboard_description }) =>
          onSave({ template_name, dashboard_description, tags, scope, variables: variables.filter(({ id }) => asked.includes(id)) })
        }
      >
        <TextField label="Name" name="template_name" required maxLength={400} defaultValue={first.template_name} />
        <Field label="Description" name="dashboard_description">
          <TextArea rows={2} defaultValue={first.dashboard_description} />
        </Field>
        <Field label="Tags">
          <MultiCombobox aria-label="Tags" placeholder="Add a tag" allowCustom options={(known.data ?? []).map((tag) => ({ value: tag, label: tag }))} values={tags} onChange={setTags} loading={known.isPending} />
        </Field>
        <RadioGroup
          label="Who can use it"
          name="scope"
          value={scope}
          onChange={setScope}
          options={[
            { value: 'team', label: 'Only this project' },
            { value: 'organization', label: 'All projects of the organisation' },
          ]}
        />
        {variables.length > 0 && (
          <div role="group" aria-label="Events to ask for" className="flex flex-col gap-2">
            <span className="font-medium">Events to ask for</span>
            <span className="text-xs text-muted">Whoever uses the template chooses these events in their own project. The others stay as they are.</span>
            {variables.map(({ id, name, description }) => (
              <Checkbox
                key={id}
                label={name}
                {...(description && { hint: description })}
                checked={asked.includes(id)}
                onChange={(on) => setAsked(on ? [...asked, id] : asked.filter((other) => other !== id))}
              />
            ))}
          </div>
        )}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            {saveLabel}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

/** Makes a template from a dashboard. */
export function SaveTemplateDialog({ dashboard, onClose }: { dashboard: Dashboard; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [variables] = useState(() => variablesOf(dashboard))
  const save = useMutation({
    mutationFn: (draft: TemplateDraft) => saveTemplate(teamId, dashboard, draft),
    onSuccess: async () => {
      onClose()
      await client.invalidateQueries({ queryKey: templatesQuery(teamId).queryKey })
      toast.success('Saved as a template', 'You find it under New dashboard.')
    },
  })
  return (
    <TemplateForm
      title="Save as dashboard template"
      first={{ template_name: dashboard.name, dashboard_description: dashboard.description, tags: dashboard.tags, scope: 'team' }}
      variables={variables}
      asked={[]}
      pending={save.isPending}
      error={save.error}
      saveLabel="Save template"
      onSave={save.mutate}
      onClose={onClose}
    />
  )
}

type Doing = { what: 'edit' | 'copy' | 'delete'; template: DashboardTemplate }

/** All templates, and what can be done with those of this project. */
export function TemplatesDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const templates = useQuery({ ...templatesQuery(teamId), enabled: open })
  const projects = useOtherProjects()
  const [search, setSearch] = useState('')
  const [doing, setDoing] = useState<Doing | null>(null)
  const [target, setTarget] = useState<string | null>(null)
  const create = useCreate(onClose)
  const done = async (message: string) => {
    setDoing(null)
    toast.success(message)
    await client.invalidateQueries({ queryKey: templatesQuery(teamId).queryKey })
  }
  const change = useMutation({
    mutationFn: ({ id, draft }: { id: string; draft: Partial<TemplateDraft> }) => updateTemplate(teamId, id, draft),
    onSuccess: () => done('Template saved'),
    onError: (error) => doing === null && toast.error('This could not be saved', error.message),
  })
  const copy = useMutation({ mutationFn: ({ id, to }: { id: string; to: number }) => copyTemplate(teamId, id, to), onSuccess: () => done('Template copied') })
  const remove = useMutation({ mutationFn: (id: string) => deleteTemplate(teamId, id), onSuccess: () => done('Template deleted') })
  const words = search.trim().toLowerCase()
  const rows = templates.data?.results.filter(({ template_name, dashboard_description, tags }) =>
    [template_name, dashboard_description, ...(tags ?? [])].some((text) => text.toLowerCase().includes(words)),
  )
  const start = (what: Doing['what'], template: DashboardTemplate) => {
    change.reset()
    copy.reset()
    remove.reset()
    setTarget(null)
    setDoing({ what, template })
  }
  return (
    <>
      <Dialog open={open} size="lg" onOpenChange={(next) => !next && onClose()} title="Manage templates" description="New dashboards can start with these.">
        <div className="flex flex-col gap-3">
          <Input type="search" aria-label="Search templates" placeholder="Search templates" value={search} onValueChange={setSearch} />
          <DataTable<DashboardTemplate>
            label="Dashboard templates"
            rows={rows}
            rowKey={({ id }) => id}
            error={templates.error}
            onRetry={() => void templates.refetch()}
            empty={<EmptyState title="No templates found">Open a dashboard and choose “Save as dashboard template” in its panel.</EmptyState>}
            rowMenu={(template) => [
              {
                label: 'Create a dashboard',
                onSelect: () => create.mutate({ use_template: template.id, template_variables: eventsFor(template.variables ?? [], {}) }),
              },
              template.is_own && { label: 'Edit', icon: <Pencil size={14} aria-hidden />, onSelect: () => start('edit', template) },
              template.is_own && {
                label: template.scope === 'organization' ? 'Make visible to this project only' : 'Make visible to the organisation',
                onSelect: () => change.mutate({ id: template.id, draft: { scope: template.scope === 'organization' ? 'team' : 'organization' } }),
              },
              template.is_own &&
                projects.length > 0 && { label: 'Copy to another project', icon: <Copy size={14} aria-hidden />, onSelect: () => start('copy', template) },
              template.is_own && { label: 'Delete', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => start('delete', template) },
            ]}
            columns={[
              {
                id: 'name',
                header: 'Name',
                sortValue: ({ template_name }) => template_name,
                cell: (template) => (
                  <span className="flex flex-col">
                    {template.is_own ? (
                      <button type="button" className="rounded-sm text-left font-medium wrap-anywhere hover:underline" onClick={() => start('edit', template)}>
                        {template.template_name}
                      </button>
                    ) : (
                      <span className="font-medium wrap-anywhere">{template.template_name}</span>
                    )}
                    <span className="line-clamp-2 text-muted">{template.dashboard_description}</span>
                  </span>
                ),
              },
              {
                id: 'tags',
                header: 'Tags',
                belowOnPhone: true,
                cell: ({ tags }) => (
                  <span className="flex flex-wrap gap-1">
                    {(tags ?? []).map((tag) => (
                      <Badge key={tag}>{tag}</Badge>
                    ))}
                  </span>
                ),
              },
              { id: 'tiles', header: 'Tiles', align: 'right', belowOnPhone: true, sortValue: ({ tiles }) => tiles.length, cell: ({ tiles }) => tiles.length },
              { id: 'scope', header: 'Type', belowOnPhone: true, sortValue: ({ scope }) => SCOPES[scope], cell: ({ scope }) => <Badge>{SCOPES[scope]}</Badge> },
              { id: 'by', header: 'Created by', belowOnPhone: true, sortValue: ({ created_by: by }) => by?.first_name || by?.email, cell: ({ created_by }) => <Author of={created_by} /> },
              { id: 'at', header: 'Created', belowOnPhone: true, sortValue: ({ created_at }) => created_at, cell: ({ created_at }) => created_at && <TimeAgo value={created_at} /> },
            ]}
          />
        </div>
      </Dialog>
      {doing?.what === 'edit' && (
        <TemplateForm
          title="Edit template"
          first={{
            template_name: doing.template.template_name,
            dashboard_description: doing.template.dashboard_description,
            tags: doing.template.tags ?? [],
            scope: doing.template.scope === 'organization' ? 'organization' : 'team',
          }}
          // Their places are in the tiles already, so none can go.
          variables={[]}
          asked={[]}
          pending={change.isPending}
          error={change.error}
          saveLabel="Save"
          onSave={({ variables: _, ...draft }) => change.mutate({ id: doing.template.id, draft })}
          onClose={() => setDoing(null)}
        />
      )}
      {doing?.what === 'copy' && (
        <Dialog open size="sm" onOpenChange={(next) => !next && setDoing(null)} title="Copy to another project">
          <Form error={copy.error} onSubmit={() => target !== null && copy.mutate({ id: doing.template.id, to: Number(target) })}>
            <Field label="Project">
              <Combobox options={projects} value={target} onChange={setTarget} />
            </Field>
            <DialogActions>
              <Button onClick={() => setDoing(null)}>Cancel</Button>
              <Button type="submit" variant="primary" disabled={target === null} loading={copy.isPending}>
                Copy
              </Button>
            </DialogActions>
          </Form>
        </Dialog>
      )}
      <ConfirmDialog
        open={doing?.what === 'delete'}
        onOpenChange={(next) => !next && setDoing(null)}
        title="Delete this template?"
        confirmLabel="Delete template"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => doing && remove.mutate(doing.template.id)}
      >
        Dashboards that were made with it stay as they are.
      </ConfirmDialog>
    </>
  )
}
