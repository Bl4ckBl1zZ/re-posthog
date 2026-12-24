import { useQuery } from '@tanstack/react-query'
import { linkOptions } from '@tanstack/react-router'
import { Bell, Braces, Database, Hash, type LucideIcon, Mail, MessageCircle, MessagesSquare, Send, UsersRound, Webhook } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'

import { templatesQuery } from './api'
import type { NewSearch } from './routes'

const ICONS: Record<string, LucideIcon> = {
  webhook: Webhook,
  http: Braces,
  slack: Hash,
  discord: MessageCircle,
  teams: UsersRound,
  mattermost: MessagesSquare,
  telegram: Send,
  ntfy: Bell,
  email: Mail,
  s3: Database,
}

/** Our own signs: the logos belong to others. */
export function KindIcon({ kind }: { kind: string }) {
  const Icon = ICONS[kind] ?? Send
  return (
    <span className="flex size-8 shrink-0 items-center justify-center rounded-md border border-line bg-sunken text-muted">
      <Icon size={16} aria-hidden />
    </span>
  )
}

interface Kind {
  id: string
  name: string
  description: string
}
const S3: Kind = { id: 's3', name: 'S3 batch export', description: 'Writes the events of each hour, day or week to files in S3, or a store that works like it.' }

/** All kinds that there are. What was chosen on the page before stays in the address. */
export function Gallery({ chosen = {}, only }: { chosen?: NewSearch; only?: 'exports' }) {
  const teamId = useTeamId()
  const templates = useQuery({ ...templatesQuery(teamId), enabled: only === undefined })
  const [search, setSearch] = useState('')
  const wanted = search.trim().toLowerCase()
  const all: Kind[] | undefined = only ? [S3] : templates.data && [...templates.data, S3]
  const rows = all?.filter(({ name, description }) => `${name} ${description}`.toLowerCase().includes(wanted))
  const linkTo = ({ id }: Kind) =>
    id === 's3'
      ? linkOptions({ to: '/project/$teamId/batch_exports/new', params: { teamId } })
      : linkOptions({ to: '/project/$teamId/destinations/new', params: { teamId }, search: { ...chosen, template: id } })
  return (
    <div className="flex flex-col gap-3">
      {!only && (
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search kinds" placeholder="Search..." value={search} onValueChange={setSearch} />
        </div>
      )}
      <div className="rounded-lg border border-line bg-surface">
        <DataTable<Kind>
          label="Kinds of destinations"
          rows={rows}
          rowKey={(row) => row.id}
          error={templates.error}
          onRetry={() => void templates.refetch()}
          rowLink={linkTo}
          empty={<EmptyState title="No kind of destination has these words" action={<Button onClick={() => setSearch('')}>Clear the search</Button>}>With “HTTP request” you can reach nearly any service.</EmptyState>}
          columns={[
            {
              id: 'name',
              header: 'Name',
              sortValue: (row) => row.name,
              cell: (row) => (
                <span className="flex items-center gap-3 py-1">
                  <KindIcon kind={row.id} />
                  <span className="min-w-0">
                    <span className="block font-semibold">{row.name}</span>
                    <span className="block font-normal text-muted">{row.description}</span>
                  </span>
                </span>
              ),
            },
            {
              id: 'create',
              header: 'Create',
              hideHeader: true,
              align: 'right',
              // The whole row leads there. The button only says so, and would be a second link to the same page.
              cell: (row) => (
                <LinkButton {...linkTo(row)} size="sm" variant="primary" tabIndex={-1} aria-hidden>
                  Create
                </LinkButton>
              ),
            },
          ]}
        />
      </div>
    </div>
  )
}
