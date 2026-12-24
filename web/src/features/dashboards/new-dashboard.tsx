import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { LayoutTemplate, Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input } from '@/components/field'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'

import { createDashboard, dashboardsKey, type DashboardTemplate, type NewDashboard, templatesQuery, type TemplateVariable } from './api'

interface OpenProps {
  open: boolean
  onClose: () => void
}

/** Makes a dashboard and goes to it. */
export function useCreate(onDone: () => void) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  return useMutation({
    mutationFn: (body: NewDashboard) => createDashboard(teamId, body),
    onSuccess: async ({ id }) => {
      void client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
      onDone()
      await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: id } })
    },
  })
}

/** What a new dashboard is called until somebody types a name. */
const NEW_NAME = 'New dashboard'

/** The events for the places of a template: how they are counted stays as the template has it. */
export function eventsFor(variables: readonly TemplateVariable[], chosen: Record<string, string>): Record<string, unknown> {
  return Object.fromEntries(
    variables.flatMap(({ id, default: usual }) => {
      const event = chosen[id] ?? usual?.event
      return event ? [[id, { math: 'dau', ...usual, kind: 'EventsNode', event, name: event }] as const] : []
    }),
  )
}

export function NewDashboardDialog({ open, onClose }: OpenProps) {
  const [asking, setAsking] = useState<DashboardTemplate | null>(null)
  const close = () => {
    setAsking(null)
    onClose()
  }
  const create = useCreate(close)
  return (
    <Dialog
      open={open}
      size="lg"
      onOpenChange={(next) => {
        if (next) return
        create.reset()
        close()
      }}
      title={asking ? 'Choose your events' : 'Create a dashboard'}
      description={asking ? `The template “${asking.template_name}” needs to know what these are called in your project.` : undefined}
    >
      {create.error && <Banner tone="danger">{create.error.message}</Banner>}
      {asking ? (
        <Events
          template={asking}
          pending={create.isPending}
          onBack={() => setAsking(null)}
          onCreate={(template_variables) => create.mutate({ use_template: asking.id, template_variables })}
        />
      ) : (
        open && (
          <Templates
            pending={create.isPending}
            onBlank={() => create.mutate({ name: NEW_NAME })}
            onPick={(template) => (template.variables?.length ? setAsking(template) : create.mutate({ use_template: template.id }))}
          />
        )
      )}
    </Dialog>
  )
}

interface TemplatesProps {
  pending: boolean
  onBlank: () => void
  onPick: (template: DashboardTemplate) => void
}

function Templates({ pending, onBlank, onPick }: TemplatesProps) {
  const templates = useQuery(templatesQuery(useTeamId()))
  const [search, setSearch] = useState('')
  const words = search.trim().toLowerCase()
  const fits = ({ template_name, dashboard_description, tags }: DashboardTemplate) =>
    [template_name, dashboard_description, ...(tags ?? [])].some((text) => text.toLowerCase().includes(words))
  const shown = (templates.data?.results ?? []).filter(fits)
  const sections = [
    { title: 'Your templates', list: shown.filter(({ scope }) => scope !== 'global') },
    { title: 'Ready-made templates', list: shown.filter(({ scope }) => scope === 'global') },
  ]
  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-48 flex-1">
          <Input type="search" aria-label="Filter templates" placeholder="Filter templates" value={search} onValueChange={setSearch} />
        </div>
        <Button variant="primary" icon={<Plus size={14} aria-hidden />} loading={pending} onClick={onBlank}>
          Start from scratch
        </Button>
      </div>
      {templates.error ? (
        <ErrorState error={templates.error} onRetry={() => void templates.refetch()} />
      ) : !templates.data ? (
        <Skeleton className="h-40 w-full" />
      ) : shown.length === 0 ? (
        <EmptyState title="No template fits">Try another word, or start from scratch.</EmptyState>
      ) : (
        sections.map(
          ({ title, list }) =>
            list.length > 0 && (
              <section key={title} aria-label={title}>
                <h3 className="mb-2 font-medium">{title}</h3>
                <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                  {list.map((template) => (
                    <button
                      key={template.id}
                      type="button"
                      aria-label={template.template_name}
                      disabled={pending}
                      onClick={() => onPick(template)}
                      className="flex min-h-28 flex-col gap-1.5 rounded-lg border border-line bg-surface p-3 text-left transition-colors hover:border-accent disabled:opacity-50"
                    >
                      <span className="flex items-center gap-2 font-medium">
                        <LayoutTemplate size={16} className="shrink-0 text-accent" aria-hidden />
                        <span className="min-w-0 wrap-anywhere">{template.template_name}</span>
                      </span>
                      <span className="line-clamp-3 text-muted">{template.dashboard_description}</span>
                      {(template.tags ?? []).length > 0 && (
                        <span className="mt-auto flex flex-wrap gap-1">
                          {template.tags?.map((tag) => <Badge key={tag}>{tag}</Badge>)}
                        </span>
                      )}
                    </button>
                  ))}
                </div>
              </section>
            ),
        )
      )}
    </div>
  )
}

interface EventsProps {
  template: DashboardTemplate
  pending: boolean
  onBack: () => void
  onCreate: (variables: Record<string, unknown>) => void
}

function Events({ template, pending, onBack, onCreate }: EventsProps) {
  const teamId = useTeamId()
  const [chosen, setChosen] = useState<Record<string, string>>({})
  const variables = template.variables ?? []
  return (
    <div className="flex flex-col gap-4">
      {variables.map(({ id, name, description, default: usual }) => {
        const event = chosen[id] ?? usual?.event
        const value: Entity | null = event ? { type: 'event', event } : null
        return (
          <div key={id} role="group" aria-label={name} className="flex flex-col gap-1">
            <span className="font-medium">{name}</span>
            {description && <span className="text-muted">{description}</span>}
            <EventPicker
              teamId={teamId}
              onlyNamed
              onlyEvents
              aria-label={`Event: ${name}`}
              value={value}
              onChange={(entity) => {
                if (entity.type === 'event' && entity.event !== null) setChosen({ ...chosen, [id]: entity.event })
              }}
            />
          </div>
        )
      })}
      <DialogActions>
        <Button onClick={onBack}>Back</Button>
        <Button variant="primary" loading={pending} onClick={() => onCreate(eventsFor(variables, chosen))}>
          Create dashboard
        </Button>
      </DialogActions>
    </div>
  )
}
