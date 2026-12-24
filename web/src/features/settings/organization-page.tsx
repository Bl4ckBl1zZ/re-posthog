import { useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { type MemberNotice, meQuery, type Organization } from '@/features/auth/api'
import { useEdits } from '@/lib/use-edits'

import { deleteOrganization, updateOrganization } from './api'
import { MemberNoticeBar } from './member-notice'
import { Logo, PicturePicker } from './picture'
import { useOrganizationSave } from './save'
import { Bordered, Setting, SettingsPage } from './setting'

const ADMINS_ONLY = 'Only administrators can change these settings.'

type Rule = {
  [Name in keyof Organization]-?: NonNullable<Organization[Name]> extends boolean ? Name : never
}[keyof Organization]

/** A rule of the organisation, saved as soon as it is pressed. */
export function RuleSwitch({ rule, label, hint, blocked = false }: { rule: Rule; label: string; hint?: string; blocked?: boolean }) {
  const { organization } = useCurrentProject()
  const { save, disabled } = useOrganizationSave()
  return (
    <Bordered>
      <Switch
        label={label}
        {...(hint !== undefined && { hint })}
        checked={organization[rule]}
        onChange={(on) => save.mutate({ [rule]: on })}
        disabled={disabled || blocked}
      />
    </Bordered>
  )
}

export function OrganizationPage() {
  const { organization, isAdmin } = useCurrentProject()
  return (
    <SettingsPage title="General">
      {!isAdmin && <Banner>{ADMINS_ONLY}</Banner>}
      <Setting id="organization-display-name" description="They stand everywhere in the app. Press “Upload” for a logo of your own.">
        <NameAndLogo key={organization.id} />
      </Setting>
      <Setting id="organization-id" description="What the API calls your organisation.">
        <div className="max-w-lg">
          <CopyField value={organization.id} label="organisation ID" />
        </div>
      </Setting>
      <Setting
        id="organization-ip-anonymization-default"
        description="New projects throw away the addresses of visitors, as many rules on privacy ask for. Projects that exist keep their own setting."
      >
        <RuleSwitch rule="default_anonymize_ips" label="Discard client IP data by default for new projects" />
      </Setting>
      <Setting
        id="organization-member-notice"
        description="A message for every member at the top of each page, with a button if you like, for example about how you treat data."
      >
        <Notice key={organization.id} saved={organization.member_notice ?? null} />
      </Setting>
    </SettingsPage>
  )
}

function NameAndLogo() {
  const { organization, isAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, changed, isDirty, edit, onSaved } = useEdits({ name: organization.name })
  const save = useMutation({
    mutationFn: (body: typeof changed) => updateOrganization(organization.id, body),
    onSuccess: async (_, sent) => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      onSaved(sent)
      toast.success('Organisation settings saved')
    },
  })
  return (
    <div className="flex flex-wrap items-start gap-6">
      <PicturePicker
        of={{ kind: 'organization', id: organization.id }}
        shown={<Logo kind="organization" id={organization.id} name={organization.name} picture={organization.picture} size="xl" />}
        hasPicture={Boolean(organization.picture)}
        noun="logo"
        disabled={!isAdmin}
      />
      <div className="max-w-120 min-w-60 flex-1">
        <Form onSubmit={() => save.mutate(changed)} error={save.error}>
          <UnsavedGuard when={isDirty} />
          <TextField
            label="Name"
            name="name"
            required
            maxLength={64}
            value={values.name}
            onValueChange={(name) => edit({ name })}
            disabled={!isAdmin}
          />
          {isAdmin && (
            <div>
              <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
                Save changes
              </Button>
            </div>
          )}
        </Form>
      </div>
    </div>
  )
}

function Notice({ saved }: { saved: MemberNotice | null }) {
  const { save, disabled } = useOrganizationSave({ message: 'Member notice saved', quiet: true })
  const { values, isDirty, edit, onSaved } = useEdits({
    message: saved?.message ?? '',
    label: saved?.action?.label ?? '',
    url: saved?.action?.url ?? '',
  })
  const message = values.message.trim()
  const [label, url] = [values.label.trim(), values.url.trim()]
  const reason = !isDirty ? 'No changes to save' : (label === '') !== (url === '') ? 'A button needs a text and an address' : undefined
  const next: MemberNotice | null = message === '' ? null : { message, action: label !== '' && url !== '' ? { label, url } : null }
  return (
    <div className="flex max-w-160 flex-col gap-4">
      <Form
        error={save.error}
        onSubmit={() => {
          const sent = values
          save.mutate({ member_notice: next }, { onSuccess: () => onSaved(sent) })
        }}
      >
        <UnsavedGuard when={isDirty} />
        <Field label="Message" name="member_notice" hint="Empty: there is no notice.">
          <TextArea
            rows={3}
            maxLength={1000}
            placeholder="What every member should read"
            value={values.message}
            onChange={({ target }) => edit({ message: target.value })}
            disabled={disabled}
          />
        </Field>
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Text of the button (optional)"
            maxLength={40}
            placeholder="Read more"
            value={values.label}
            onValueChange={(next) => edit({ label: next })}
            disabled={disabled}
          />
          <TextField
            label="Address of the button (optional)"
            type="url"
            pattern="https?://.+"
            placeholder="https://example.com/policy"
            value={values.url}
            onValueChange={(next) => edit({ url: next })}
            disabled={disabled}
          />
        </div>
        {next && (
          <div>
            <p className="mb-1 text-xs text-muted">Preview</p>
            <MemberNoticeBar notice={next} />
          </div>
        )}
        {!disabled && (
          <div className="flex gap-2">
            <Button type="submit" variant="primary" loading={save.isPending} disabledReason={save.isPending ? undefined : reason}>
              Save
            </Button>
            {saved && (
              <Button
                onClick={() => save.mutate({ member_notice: null }, { onSuccess: () => edit({ message: '', label: '', url: '' }) })}
              >
                Remove notice
              </Button>
            )}
          </div>
        )}
      </Form>
    </div>
  )
}

/** One domain in each line, as people write them. */
const toDomains = (text: string) => text.split(/[\s,;]+/).filter(Boolean)

export function OrganizationAuthenticationPage() {
  const { organization, isAdmin } = useCurrentProject()
  const { save } = useOrganizationSave({ quiet: true })
  const { values, isDirty, edit, onSaved } = useEdits({ domains: organization.allowed_domains.join('\n') })
  return (
    <SettingsPage title="Authentication">
      {!isAdmin && <Banner>{ADMINS_ONLY}</Banner>}
      <Setting id="authentication-domains" description="Only people with an e-mail address of these domains get in.">
        <div className="max-w-lg">
          <Form
            error={save.error}
            onSubmit={() => {
              const sent = values
              save.mutate({ allowed_domains: toDomains(values.domains) }, { onSuccess: () => onSaved(sent) })
            }}
          >
            <UnsavedGuard when={isDirty} />
            <Field
              label="Only let in these e-mail domains"
              name="allowed_domains"
              hint="One in each line, such as example.com. Members with another address lose access at once, also owners. Empty means that every address may join. Invitations then only go out by e-mail: on a server that cannot send any, nobody has to prove that an address is theirs."
            >
              <TextArea rows={3} value={values.domains} onChange={({ target }) => edit({ domains: target.value })} disabled={!isAdmin} />
            </Field>
            {isAdmin && (
              <div>
                <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
                  Save domains
                </Button>
              </div>
            )}
          </Form>
        </div>
      </Setting>
    </SettingsPage>
  )
}

export function OrganizationSecurityPage() {
  const { isAdmin } = useCurrentProject()
  return (
    <SettingsPage title="Security">
      {!isAdmin && <Banner>{ADMINS_ONLY}</Banner>}
      <Setting id="organization-security" description="Rules for the whole organisation.">
        <div className="flex flex-col gap-2">
          <RuleSwitch
            rule="allow_publicly_shared_resources"
            label="Allow publicly shared resources"
            hint="Links to dashboards, insights and recordings for people without an account. Turning this off closes all of them, for administrators too. They open again when you turn it on. Pages of surveys stay open."
          />
          <RuleSwitch
            rule="members_can_see_org_members"
            label="Members can see all members"
            hint="Without this they see themselves, and who is listed in a private project with them. Whoever may invite people still learns if an address belongs to a member."
          />
        </div>
      </Setting>
      <Setting id="organization-personal-api-keys" description="Whether keys that belong to people work in this organisation.">
        <RuleSwitch
          rule="members_can_use_personal_api_keys"
          label="Members can use personal API keys"
          hint="Administrators and owners always can. Without this the keys of members are refused here. Only feature flags in server SDKs go on."
        />
      </Setting>
    </SettingsPage>
  )
}

export function OrganizationDangerZonePage() {
  const { organization, isOwner } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const remove = useMutation({
    mutationFn: () => deleteOrganization(organization.id),
    onSuccess: () => window.location.assign('/'),
  })
  return (
    <SettingsPage title="Delete organisation">
      <Setting
        id="organization-delete"
        description={`Deletes ${organization.name}, all its projects and all their data for good. Members lose access at once.`}
      >
        <Button variant="danger" disabledReason={isOwner ? undefined : 'Only owners can do this.'} onClick={() => setOpen(true)}>
          Delete organisation
        </Button>
        <ConfirmDialog
          open={open}
          onOpenChange={setOpen}
          title={`Delete ${organization.name}?`}
          confirmLabel="Delete organisation"
          typeToConfirm={organization.name}
          onConfirm={() => remove.mutate()}
          pending={remove.isPending}
          error={remove.error}
        >
          The organisation and all its projects are gone for everyone at once, and events sent to them are lost. The data is deleted
          after 24 hours. Until then an administrator of the installation can bring it back, and after that nobody can.
        </ConfirmDialog>
      </Setting>
    </SettingsPage>
  )
}
