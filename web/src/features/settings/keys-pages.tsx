import { type QueryKey, useQuery, useQueryClient } from '@tanstack/react-query'
import { Ellipsis, Plus } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Menu, MenuItem } from '@/components/menu'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'
import { formatDateTime } from '@/lib/format'

import {
  type ApiKey,
  createPersonalKey,
  createServerKey,
  deletePersonalKey,
  deleteServerKey,
  type KeyValues,
  listPersonalKeys,
  listServerKeys,
  rollPersonalKey,
  rollServerKey,
  updatePersonalKey,
  updateServerKey,
} from './api'
import { KeyDialog, type KeyKind, KeyReadyDialog, KIND_NAMES, RollDialog, usePlaces } from './key-dialogs'
import { isExpired } from './key-expiry'
import { Setting, SettingsPage } from './setting'

export function ApiKeysPage() {
  const { organization, team, isAdmin } = useCurrentProject()
  const example = `curl ${window.location.origin}/api/projects/${team.id}/insights/ \\
  -H 'Authorization: Bearer <your key>'`
  const mayUse = isAdmin || organization.members_can_use_personal_api_keys
  return (
    <SettingsPage title="Personal API keys">
      <Setting
        id="personal-api-keys"
        description="These keys let scripts and other tools use the API in your name. A key can do at most what you can do. Anyone who has it can act as you, so treat it like a password."
      >
        <Keys
          kind="personal"
          queryKey={['personal-api-keys']}
          list={listPersonalKeys}
          create={createPersonalKey}
          update={updatePersonalKey}
          roll={rollPersonalKey}
          remove={deletePersonalKey}
          {...(!mayUse && { blocked: `${organization.name} does not let members use personal API keys.` })}
        />
        <div className="mt-6 max-w-160">
          <p className="mb-2 font-medium">How to use a key</p>
          <CodeBlock code={example} label="Example" />
        </div>
      </Setting>
    </SettingsPage>
  )
}

export function ServerKeysPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  return (
    <SettingsPage title="Project secret API keys">
      <Setting
        id="environment-secret-api-keys"
        description="These keys allow a very limited set of things, such as to load the rules of feature flags in your servers. Unlike personal API keys, they belong to the project and not to a person. Keep them secret: they can give access to its data."
      >
        {isProjectAdmin ? (
          <Keys
            key={team.id}
            kind="secret"
            queryKey={['server-keys', team.id]}
            list={(signal) => listServerKeys(team.id, signal)}
            create={(body) => createServerKey(team.id, body)}
            update={(id, body) => updateServerKey(team.id, id, body)}
            roll={(id, expires_at) => rollServerKey(team.id, id, expires_at)}
            remove={(id) => deleteServerKey(team.id, id)}
          />
        ) : (
          <Banner>Only administrators can see and make project secret API keys.</Banner>
        )}
      </Setting>
    </SettingsPage>
  )
}

interface KeysProps {
  kind: KeyKind
  queryKey: QueryKey
  list: (signal: AbortSignal) => Promise<ApiKey[]>
  create: (body: KeyValues) => Promise<ApiKey>
  update: (id: string, body: Partial<KeyValues>) => Promise<ApiKey>
  roll: (id: string, expires_at?: string | null) => Promise<ApiKey>
  remove: (id: string) => Promise<unknown>
  /** Why no new one can be made. */
  blocked?: string
}

type Open = { dialog: 'new' } | { dialog: 'edit' | 'roll' | 'delete'; apiKey: ApiKey } | { dialog: 'ready'; apiKey: ApiKey; old: string | null }

function Keys({ kind, queryKey, list, create, update, roll, remove, blocked }: KeysProps) {
  const queryClient = useQueryClient()
  const keys = useQuery({ queryKey, queryFn: ({ signal }) => list(signal) })
  const [open, setOpen] = useState<Open | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey })
  const isPersonal = kind === 'personal'
  const noun = KIND_NAMES[kind]
  const capital = noun.charAt(0).toUpperCase() + noun.slice(1)
  const deletion = useMutation({
    mutationFn: remove,
    onSuccess: async () => {
      await refresh()
      setOpen(null)
      toast.success(`${capital} deleted`)
    },
  })
  const edit = (apiKey: ApiKey) => setOpen({ dialog: 'edit', apiKey })

  const columns: Column<ApiKey>[] = [
    {
      id: 'label',
      header: 'Label',
      sortValue: (key) => key.label,
      cell: (key) => (
        <span className={cx('flex flex-col items-start', isExpired(key.expires_at) && 'opacity-60')}>
          <button type="button" className="text-left font-semibold wrap-anywhere hover:text-accent" onClick={() => edit(key)}>
            {key.label}
          </button>
          {key.description && (
            <Tooltip content={key.description}>
              <span tabIndex={0} className="max-w-60 truncate text-xs text-muted">
                {key.description}
              </span>
            </Tooltip>
          )}
        </span>
      ),
    },
    { id: 'status', belowOnPhone: true, header: 'Status', cell: (key) => <Status apiKey={key} blocked={blocked} /> },
    { id: 'mask', belowOnPhone: true, header: 'Secret key', cell: (key) => <code className="font-mono text-xs">{key.mask_value}</code> },
    {
      id: 'scopes',
      belowOnPhone: true,
      header: 'Scopes',
      cell: (key) => (key.scopes.includes('*') ? <Badge tone="warning">All access</Badge> : <Tags names={key.scopes} onMore={() => edit(key)} />),
    },
    ...(isPersonal
      ? [
          {
            id: 'places',
            belowOnPhone: true,
            header: 'Org & project access',
            cell: (key: ApiKey) => <Places apiKey={key} onMore={() => edit(key)} />,
          },
        ]
      : []),
    {
      id: 'expires',
      belowOnPhone: true,
      header: 'Expires',
      // Those that never end come last.
      sortValue: (key) => key.expires_at,
      cell: (key) =>
        key.expires_at ? <span className="whitespace-nowrap">{formatDateTime(key.expires_at)}</span> : <span className="text-muted">Never</span>,
    },
    // Personal ones are all of the same person.
    ...(isPersonal
      ? []
      : [{ id: 'author', belowOnPhone: true, header: 'Created by', cell: (key: ApiKey) => <Author of={key.created_by} />, sortValue: (key: ApiKey) => key.created_by?.name }]),
    {
      id: 'used',
      belowOnPhone: true,
      header: 'Last used',
      cell: (key) => <TimeAgo value={key.last_used_at} />,
      sortValue: (key) => key.last_used_at,
    },
    {
      id: 'created',
      belowOnPhone: true,
      header: 'Created',
      cell: (key) => <TimeAgo value={key.created_at} />,
      sortValue: (key) => key.created_at,
    },
    ...(isPersonal
      ? []
      : [
          {
            id: 'rolled',
            belowOnPhone: true,
            header: 'Last rolled',
            cell: (key: ApiKey) => <TimeAgo value={key.last_rolled_at} />,
            sortValue: (key: ApiKey) => key.last_rolled_at,
          },
        ]),
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (key) => (
        <Menu align="end" trigger={<IconButton size="sm" label={`Actions for ${key.label}`} icon={<Ellipsis size={14} aria-hidden />} />}>
          <MenuItem onSelect={() => edit(key)}>Edit</MenuItem>
          <MenuItem onSelect={() => setOpen({ dialog: 'roll', apiKey: key })}>Roll</MenuItem>
          <MenuItem
            danger
            onSelect={() => {
              deletion.reset()
              setOpen({ dialog: 'delete', apiKey: key })
            }}
          >
            Delete
          </MenuItem>
        </Menu>
      ),
    },
  ]

  const close = () => setOpen(null)
  return (
    <>
      <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setOpen({ dialog: 'new' })} disabledReason={blocked}>
        Create {noun}
      </Button>
      <div className="mt-4 rounded-md border border-line bg-surface">
        <DataTable
          label={`${capital}s`}
          columns={columns}
          rows={keys.data}
          rowKey={(key) => key.id}
          error={keys.error}
          onRetry={() => void keys.refetch()}
          defaultSort={{ column: 'created', descending: true }}
          empty={<EmptyState title={`No ${noun}s yet`}>Make one for each script or tool, so that you can take it away alone.</EmptyState>}
        />
      </div>
      {open?.dialog === 'new' && (
        <KeyDialog
          kind={kind}
          saved={null}
          save={create}
          onSaved={(apiKey) => {
            setOpen({ dialog: 'ready', apiKey, old: null })
            return refresh()
          }}
          onClose={close}
        />
      )}
      {open?.dialog === 'edit' && (
        <KeyDialog
          kind={kind}
          saved={open.apiKey}
          save={(body) => update(open.apiKey.id, body)}
          onSaved={async () => {
            await refresh()
            close()
            toast.success(`${capital} saved`)
          }}
          onClose={close}
        />
      )}
      {open?.dialog === 'roll' && (
        <RollDialog
          apiKey={open.apiKey}
          roll={(expires_at) => roll(open.apiKey.id, expires_at)}
          onRolled={(apiKey) => {
            setOpen({ dialog: 'ready', apiKey, old: open.apiKey.mask_value })
            return refresh()
          }}
          onClose={close}
        />
      )}
      {open?.dialog === 'ready' && <KeyReadyDialog kind={kind} apiKey={open.apiKey} old={open.old} onClose={close} />}
      <ConfirmDialog
        open={open?.dialog === 'delete'}
        onOpenChange={(next) => !next && close()}
        title={`Delete key “${open?.dialog === 'delete' ? open.apiKey.label : ''}”?`}
        confirmLabel="Delete key"
        onConfirm={() => open?.dialog === 'delete' && deletion.mutate(open.apiKey.id)}
        pending={deletion.isPending}
        error={deletion.error}
      >
        This cannot be undone. Make sure that nothing uses the key any more: it stops working at once.
      </ConfirmDialog>
    </>
  )
}

function Status({ apiKey, blocked }: { apiKey: ApiKey; blocked: string | undefined }) {
  const help = (tone: 'danger' | 'warning', label: string, content: ReactNode) => (
    <Tooltip content={content}>
      <span tabIndex={0} className="rounded-sm">
        <Badge tone={tone}>{label}</Badge>
      </span>
    </Tooltip>
  )
  if (isExpired(apiKey.expires_at)) return help('danger', 'Expired', 'This key has expired and no longer works. Edit it to set a new expiry, or delete it.')
  // Other organisations can still let it in.
  if (blocked !== undefined) return help('warning', 'Partial restrictions', blocked)
  return <Badge tone="success">Active</Badge>
}

/** So many stand in the table. */
const SHOWN = 4

function Tags({ names, onMore }: { names: readonly string[]; onMore: () => void }) {
  return (
    <span className="flex min-w-40 flex-wrap items-center gap-1">
      {names.slice(0, SHOWN).map((name) => (
        <Badge key={name}>{name}</Badge>
      ))}
      {names.length > SHOWN && (
        <Tooltip content={names.slice(SHOWN).join(', ')}>
          <button type="button" onClick={onMore} className="text-xs font-medium text-accent">
            +{names.length - SHOWN} more
          </button>
        </Tooltip>
      )}
    </span>
  )
}

function Places({ apiKey, onMore }: { apiKey: ApiKey; onMore: () => void }) {
  const me = useMe()
  const teams = apiKey.scoped_teams ?? []
  const organizations = apiKey.scoped_organizations ?? []
  const places = usePlaces(teams.length > 0)
  if (teams.length + organizations.length === 0) return <Badge tone="warning">All access</Badge>
  const names = [
    ...organizations.map((id) => me.organizations.find((one) => one.id === id)?.name ?? 'An organisation that you have left'),
    ...teams.map((id) => places.find((one) => one.id === id)?.label ?? `Project ${id}`),
  ]
  return <Tags names={names} onMore={onMore} />
}
