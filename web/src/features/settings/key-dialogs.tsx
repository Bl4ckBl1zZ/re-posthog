import { useQueries } from '@tanstack/react-query'
import { Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { request } from '@/api/request'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import type { Organization } from '@/features/auth/api'
import { formatDateTime } from '@/lib/format'

import type { ApiKey, KeyValues } from './api'
import { EXPIRIES, expiresAt, type Expiry, expiryOptions } from './key-expiry'
import { ScopePicker } from './scope-picker'
import { type Preset, PRESETS, sameScopes, SCOPE_GROUPS, SERVER_PRESETS, SERVER_SCOPES } from './scopes'
import { Segmented } from './segmented'

export type KeyKind = 'personal' | 'secret'

export const KIND_NAMES: Record<KeyKind, string> = { personal: 'personal API key', secret: 'project secret API key' }

/** What a project is called when it is chosen: with its organisation if there are several, and with its environment. */
interface Place {
  id: number
  label: string
}

/** Every environment that this person can open, also those of other organisations. */
export function usePlaces(enabled: boolean): Place[] {
  const me = useMe()
  const { organization } = useCurrentProject()
  const others = useQueries({
    queries: me.organizations
      .filter(({ id }) => id !== organization.id)
      .map(({ id }) => ({
        queryKey: ['organization', id],
        queryFn: ({ signal }: { signal: AbortSignal }) => request<Organization>('GET', `/api/organizations/${id}/`, { signal }),
        // One that asks for a second factor says no.
        retry: false,
        enabled,
      })),
  })
  const all = [organization, ...others.flatMap(({ data }) => (data ? [data] : []))]
  return all.flatMap(({ name, projects }) =>
    projects.flatMap((project) =>
      project.environments.map((environment) => ({
        id: environment.id,
        label: [all.length > 1 && name, project.name, project.environments.length > 1 && environment.name].filter(Boolean).join(' / '),
      })),
    ),
  )
}

type Limit = 'all' | 'organizations' | 'teams'

const LIMITS: { value: Limit; label: string }[] = [
  { value: 'all', label: 'All access' },
  { value: 'organizations', label: 'Organisations' },
  { value: 'teams', label: 'Projects' },
]

interface KeyDialogProps {
  kind: KeyKind
  /** Null for a new one. */
  saved: ApiKey | null
  save: (body: KeyValues) => Promise<ApiKey>
  onSaved: (key: ApiKey) => Promise<unknown>
  onClose: () => void
}

/** Makes a key or changes one. A new one has no access until somebody chooses it. */
export function KeyDialog({ kind, saved, save, onSaved, onClose }: KeyDialogProps) {
  const isPersonal = kind === 'personal'
  const me = useMe()
  const savedLimit: Limit = saved?.scoped_teams?.length ? 'teams' : saved?.scoped_organizations?.length ? 'organizations' : 'all'
  const [label, setLabel] = useState(saved?.label ?? '')
  const [description, setDescription] = useState(saved?.description ?? '')
  const [isDescribed, setDescribed] = useState(description !== '')
  const [expiry, setExpiry] = useState<Expiry>(saved?.expires_at ? 'keep' : 'never')
  const [limit, setLimit] = useState<Limit>(savedLimit)
  const [teams, setTeams] = useState((saved?.scoped_teams ?? []).map(String))
  const [organizations, setOrganizations] = useState(saved?.scoped_organizations ?? [])
  const [scopes, setScopes] = useState(saved?.scopes ?? [])
  const places = usePlaces(isPersonal && limit === 'teams')

  const change = useMutation({
    mutationFn: save,
    // The value of a new key stays in the dialog that shows it, and is gone when that closes.
    gcTime: 0,
    onSuccess: onSaved,
  })

  const isChanged =
    saved === null ||
    label.trim() !== saved.label ||
    description.trim() !== (saved.description ?? '') ||
    (expiry !== 'keep' && !(expiry === 'never' && !saved.expires_at)) ||
    limit !== savedLimit ||
    (limit === 'teams' && !sameScopes(teams, (saved.scoped_teams ?? []).map(String))) ||
    (limit === 'organizations' && !sameScopes(organizations, saved.scoped_organizations ?? [])) ||
    !sameScopes(scopes, saved.scopes)
  const reason = !isChanged
    ? 'No changes to save'
    : label.trim() === ''
      ? 'Add a label'
      : scopes.length === 0
        ? 'Select at least one scope'
        : limit === 'organizations' && organizations.length === 0
          ? 'Select at least one organisation'
          : limit === 'teams' && teams.length === 0
            ? 'Select at least one project'
            : undefined

  const submit = () => {
    if (reason !== undefined) return
    const at = expiresAt(expiry)
    change.mutate({
      label: label.trim(),
      scopes,
      ...(isPersonal && {
        description: description.trim(),
        ...(at !== undefined && { expires_at: at }),
        scoped_teams: limit === 'teams' ? teams.map(Number) : null,
        scoped_organizations: limit === 'organizations' ? organizations : null,
      }),
    })
  }

  const presets = isPersonal ? PRESETS : SERVER_PRESETS
  const choose = (value: string) => {
    const preset: Preset | undefined = presets.find((one) => one.value === value)
    if (!preset) return
    setScopes(preset.scopes)
    if (preset.everywhere) setLimit('all')
  }
  const at = expiresAt(expiry)
  return (
    <Dialog
      open
      size="md"
      // The key may exist already. Closing now would lose it.
      closable={!change.isPending}
      onOpenChange={(open) => !open && onClose()}
      title={`${saved ? 'Edit' : 'Create'} ${KIND_NAMES[kind]}`}
    >
      <Form onSubmit={submit} error={change.error}>
        <div>
          <TextField
            label="Label"
            name="label"
            value={label}
            onValueChange={setLabel}
            maxLength={40}
            autoComplete="off"
            autoFocus
            placeholder={isPersonal ? 'For example “Reports bot” or “Zapier”' : 'e.g. CI/CD pipeline'}
          />
          {isPersonal && !isDescribed && (
            <div className="mt-1">
              <Button size="sm" variant="ghost" icon={<Plus size={12} aria-hidden />} onClick={() => setDescribed(true)}>
                Add description
              </Button>
            </div>
          )}
        </div>
        {isPersonal && isDescribed && (
          <Field label="Description (optional)" name="description">
            <TextArea
              rows={2}
              maxLength={1000}
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              placeholder="What is this key used for, and where? For example a link to the integration using it"
            />
          </Field>
        )}
        {isPersonal && (
          <>
            <Field
              label="Expiration"
              name="expires_at"
              hint={at === undefined ? undefined : at === null ? 'The key keeps working until you delete it.' : `The key stops working on ${formatDateTime(at)}.`}
            >
              <Select options={expiryOptions(saved?.expires_at)} value={expiry} onChange={setExpiry} />
            </Field>
            <div className="flex flex-col gap-2">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-medium">Organisation & project access</span>
                <Segmented label="Organisation & project access" options={LIMITS} value={limit} onChange={setLimit} />
              </div>
              {limit === 'all' && <p className="text-muted">This will allow access to all organisations and projects you’re in.</p>}
              {limit === 'organizations' && (
                <>
                  <p className="text-muted">This will only allow access to selected organisations and all projects within them.</p>
                  <MultiCombobox
                    aria-label="Organisations"
                    placeholder="Select organisations…"
                    options={me.organizations.map(({ id, name }) => ({ value: id, label: name }))}
                    values={organizations}
                    onChange={setOrganizations}
                  />
                </>
              )}
              {limit === 'teams' && (
                <>
                  <p className="text-muted">This will only allow access to selected projects.</p>
                  <MultiCombobox
                    aria-label="Projects"
                    placeholder="Select projects…"
                    options={places.map(({ id, label: name }) => ({ value: String(id), label: name }))}
                    values={teams}
                    onChange={setTeams}
                  />
                </>
              )}
            </div>
          </>
        )}
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="font-medium">Scopes</span>
            <Select
              aria-label="Preset"
              inline
              placeholder="Select preset"
              options={presets}
              value={presets.find((preset) => sameScopes(preset.scopes, scopes))?.value ?? ''}
              onChange={choose}
            />
          </div>
          {isPersonal ? (
            <p className="text-muted">
              Give the key only what it needs to do its job. You can add or take away scopes later. It can never do anything that your account may not do.
            </p>
          ) : (
            <p className="text-muted">Project secret API keys have limited scopes. Select only the permissions needed.</p>
          )}
          {scopes.includes('*') ? (
            <Banner tone="warning">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span>
                  <b>This personal API key has full access to everything that keys can do!</b> Better limit it to what it needs.
                </span>
                <Button size="sm" onClick={() => setScopes([])}>
                  Reset
                </Button>
              </div>
            </Banner>
          ) : isPersonal ? (
            <ScopePicker groups={SCOPE_GROUPS} value={scopes} onChange={setScopes} />
          ) : (
            <ScopePicker groups={SECRET_GROUPS} value={scopes} onChange={setScopes} only={SERVER_SCOPES} flat />
          )}
        </div>
        <DialogActions>
          <Button onClick={onClose} disabled={change.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={change.isPending} disabledReason={reason}>
            {saved ? (isPersonal ? 'Save key' : 'Save') : 'Create key'}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

const SECRET_GROUPS = SCOPE_GROUPS.flatMap((group) => {
  const objects = group.objects
    .filter(({ object }) => SERVER_SCOPES.some((scope) => scope.startsWith(`${object}:`)))
    // The notes are about personal keys.
    .map(({ object, label }) => ({ object, label }))
  return objects.length > 0 ? [{ ...group, objects }] : []
})

/** Shows the value of a new or renewed key, once. */
export function KeyReadyDialog({ kind, apiKey, old, onClose }: { kind: KeyKind; apiKey: ApiKey; old: string | null; onClose: () => void }) {
  const name = KIND_NAMES[kind]
  const capital = name.charAt(0).toUpperCase() + name.slice(1)
  return (
    <Dialog open sticky onOpenChange={(open) => !open && onClose()} title={`${capital} ${old === null ? 'ready' : 'rolled'}`}>
      <div className="flex flex-col gap-4">
        <p>
          {old === null ? `You can now use key “${apiKey.label}” for authentication:` : `Your key “${apiKey.label}” has been rolled:`}
        </p>
        <CopyField value={apiKey.value ?? ''} label="key" />
        <Banner tone="warning">
          {old !== null && `Your previous key “${old}” is no longer valid. `}
          For security reasons the value above will never be shown again. Copy it to your destination right away.
        </Banner>
        <DialogActions>
          <Button variant="primary" onClick={onClose}>
            I have copied it
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

interface RollDialogProps {
  apiKey: ApiKey
  /** Undefined for a key that cannot expire. */
  roll: (expires_at: string | null | undefined) => Promise<ApiKey>
  hasExpiry: boolean
  onRolled: (key: ApiKey) => Promise<unknown>
  onClose: () => void
}

/** A new value for the same key. */
export function RollDialog({ apiKey, roll, hasExpiry, onRolled, onClose }: RollDialogProps) {
  const [expiry, setExpiry] = useState<Expiry>(apiKey.expires_at ? '30' : 'never')
  const change = useMutation({
    mutationFn: () => roll(hasExpiry ? expiresAt(expiry) : undefined),
    gcTime: 0,
    onSuccess: onRolled,
  })
  return (
    <Dialog
      open
      size="sm"
      closable={!change.isPending}
      onOpenChange={(open) => !open && onClose()}
      title={`Roll key “${apiKey.label}”?`}
      description="This will generate a new key. The old key will immediately stop working."
    >
      <div className="flex flex-col gap-4">
        {hasExpiry && (
          <Field label="New key expires">
            <Select options={EXPIRIES} value={expiry} onChange={setExpiry} />
          </Field>
        )}
        {change.error && <Banner tone="danger">{change.error.message}</Banner>}
        <DialogActions>
          <Button onClick={onClose} disabled={change.isPending}>
            Cancel
          </Button>
          <Button variant="danger" loading={change.isPending} onClick={() => change.mutate()}>
            Roll
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
