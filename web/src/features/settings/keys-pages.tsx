import { type QueryKey, useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound, Plus, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CodeBlock, CopyField } from '@/components/code-block'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import {
  type ApiKey,
  createPersonalKey,
  createServerKey,
  deletePersonalKey,
  deleteServerKey,
  listPersonalKeys,
  listServerKeys,
} from './api'
import { type Access, describeScopes, SCOPE_OBJECTS, toScopes } from './scopes'

export function ApiKeysPage() {
  const { team } = useCurrentProject()
  const example = `curl ${window.location.origin}/api/projects/${team.id}/insights/ \\
  -H 'Authorization: Bearer <your key>'`
  return (
    <>
      <PageHeader title="Personal API keys" description="Let scripts and tools use the API in your name." />
      <div className="flex flex-col gap-5">
        <KeyList
          title="Your keys"
          queryKey={['personal-api-keys']}
          load={listPersonalKeys}
          onCreate={createPersonalKey}
          onDelete={deletePersonalKey}
          renderScopes={(value, onChange) => <PersonalScopes value={value} onChange={onChange} />}
          initialScopes={['*']}
          about="A key can do at most what you can do. Anyone who has it can act as you."
        />
        <Panel title="How to use a key">
          <CodeBlock code={example} label="Example" />
        </Panel>
      </div>
    </>
  )
}

/** Local evaluation and remote configuration are all that a server SDK reads. */
const SERVER_SCOPES = ['feature_flag:read']

export function ServerKeysPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  return (
    <>
      <PageHeader
        title="Server keys"
        description="Let your servers load feature flag rules and evaluate flags themselves. A server key belongs to the project, not to a person."
      />
      {isProjectAdmin ? (
        <KeyList
          key={team.id}
          title="Keys of this project"
          queryKey={['server-keys', team.id]}
          load={(signal) => listServerKeys(team.id, signal)}
          onCreate={(body) => createServerKey(team.id, body)}
          onDelete={(id) => deleteServerKey(team.id, id)}
          initialScopes={SERVER_SCOPES}
          about="The key can read all feature flags of this project. Never put it in a web page or an app."
        />
      ) : (
        <Banner>Only administrators can see and make server keys.</Banner>
      )}
    </>
  )
}

interface KeyListProps {
  title: string
  queryKey: QueryKey
  load: (signal: AbortSignal) => Promise<ApiKey[]>
  onCreate: (body: { label: string; scopes: string[] }) => Promise<ApiKey>
  onDelete: (id: string) => Promise<unknown>
  initialScopes: string[]
  renderScopes?: (scopes: string[], onChange: (scopes: string[]) => void) => ReactNode
  about: string
}

function KeyList({ title, queryKey, load, onCreate, onDelete, initialScopes, renderScopes, about }: KeyListProps) {
  const queryClient = useQueryClient()
  const keys = useQuery({ queryKey, queryFn: ({ signal }) => load(signal) })
  const [creating, setCreating] = useState(false)
  const [deleting, setDeleting] = useState<ApiKey | null>(null)
  const refresh = () => queryClient.invalidateQueries({ queryKey })
  const remove = useMutation({
    mutationFn: onDelete,
    onSuccess: async () => {
      await refresh()
      setDeleting(null)
      toast.success('Key deleted')
    },
  })

  const columns: Column<ApiKey>[] = [
    {
      id: 'label',
      header: 'Name',
      cell: (key) => <span className="font-medium">{key.label}</span>,
      sortValue: (key) => key.label,
    },
    { id: 'mask', header: 'Key', belowOnPhone: true, cell: (key) => <code className="font-mono text-xs">{key.mask_value}</code> },
    {
      id: 'scopes',
      belowOnPhone: true,
      header: 'Access',
      cell: (key) => <span className="line-clamp-2 min-w-40">{describeScopes(key.scopes)}</span>,
    },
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
    {
      id: 'delete',
      header: 'Delete',
      hideHeader: true,
      align: 'right',
      cell: (key) => (
        <IconButton
          label={`Delete ${key.label}`}
          size="sm"
          icon={<Trash2 size={14} aria-hidden />}
          onClick={() => {
            remove.reset()
            setDeleting(key)
          }}
        />
      ),
    },
  ]

  return (
    <Panel
      title={title}
      flush
      actions={
        <Button icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
          New key
        </Button>
      }
    >
      <DataTable
        label={title}
        columns={columns}
        rows={keys.data}
        rowKey={(key) => key.id}
        error={keys.error}
        onRetry={() => void keys.refetch()}
        defaultSort={{ column: 'created', descending: true }}
        empty={
          <EmptyState icon={<KeyRound size={20} aria-hidden />} title="No keys yet">
            {about}
          </EmptyState>
        }
      />
      {creating && (
        <CreateKeyDialog
          about={about}
          initialScopes={initialScopes}
          {...(renderScopes && { renderScopes })}
          onCreate={onCreate}
          onCreated={() => void refresh()}
          onClose={() => setCreating(false)}
        />
      )}
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title={`Delete ${deleting?.label ?? 'key'}?`}
        confirmLabel="Delete key"
        onConfirm={() => deleting && remove.mutate(deleting.id)}
        pending={remove.isPending}
        error={remove.error}
      >
        Everything that uses this key loses access at once. This cannot be undone.
      </ConfirmDialog>
    </Panel>
  )
}

interface CreateKeyDialogProps extends Pick<KeyListProps, 'about' | 'initialScopes' | 'renderScopes' | 'onCreate'> {
  onCreated: () => void
  onClose: () => void
}

function CreateKeyDialog({ about, initialScopes, renderScopes, onCreate, onCreated, onClose }: CreateKeyDialogProps) {
  const [scopes, setScopes] = useState(initialScopes)
  // The value stays in this dialog only, and is gone when it closes.
  const create = useMutation({
    mutationFn: ({ label }: { label: string }) => onCreate({ label, scopes }),
    onSuccess: onCreated,
    gcTime: 0,
  })
  if (create.data) {
    return (
      <Dialog open sticky onOpenChange={(open) => !open && onClose()} title="Copy your key now">
        <div className="flex flex-col gap-4">
          <Banner tone="warning">This is the only time you can see it. If you lose it, make a new one.</Banner>
          <CopyField value={create.data.value ?? ''} label="key" />
          <DialogActions>
            <Button variant="primary" onClick={onClose}>
              I have copied it
            </Button>
          </DialogActions>
        </div>
      </Dialog>
    )
  }
  return (
    <Dialog
      open
      // The key may exist already. Closing now would lose it.
      closable={!create.isPending}
      onOpenChange={(open) => !open && onClose()}
      title="New key"
      description={about}
    >
      <Form<{ label: string }> onSubmit={create.mutate} error={create.error}>
        <TextField
          label="Name"
          name="label"
          required
          maxLength={40}
          autoComplete="off"
          hint="What it is for, such as “Nightly export”."
        />
        {renderScopes?.(scopes, setScopes)}
        <DialogActions>
          <Button onClick={onClose} disabled={create.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={create.isPending} disabled={scopes.length === 0}>
            Create key
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

const ACCESS: { value: Access; label: string }[] = [
  { value: 'none', label: 'No access' },
  { value: 'read', label: 'Read' },
  { value: 'write', label: 'Read and write' },
]

function PersonalScopes({ value, onChange }: { value: string[]; onChange: (scopes: string[]) => void }) {
  const [access, setAccess] = useState<Record<string, Access>>({})
  const full = value.includes('*')
  return (
    <div className="flex flex-col gap-2">
      <p className="font-medium">Access</p>
      <Select
        aria-label="Access"
        options={[
          { value: 'full', label: 'Full access', description: 'All that you can do, except changing who has access' },
          { value: 'limited', label: 'Limited', description: 'Only what you choose' },
        ]}
        value={full ? 'full' : 'limited'}
        onChange={(next) => onChange(next === 'full' ? ['*'] : toScopes(access))}
      />
      {!full && (
        <ul className="max-h-72 overflow-y-auto rounded-md border border-line p-1" aria-label="Access by area">
          {SCOPE_OBJECTS.map(({ object, label, note }) => (
            <li key={object} className="flex items-center justify-between gap-3 py-0.5 pl-2">
              <span className="flex min-w-0 flex-col">
                {label}
                {note && <span className="text-xs text-muted">{note}</span>}
              </span>
              <Select
                aria-label={`Access to ${label}`}
                inline
                options={ACCESS}
                value={access[object] ?? 'none'}
                onChange={(level) => {
                  const next = { ...access, [object]: level }
                  setAccess(next)
                  onChange(toScopes(next))
                }}
              />
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
