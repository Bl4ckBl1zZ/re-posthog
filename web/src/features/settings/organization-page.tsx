import { useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { meQuery } from '@/features/auth/api'
import { useEdits } from '@/lib/use-edits'

import { deleteOrganization, updateOrganization } from './api'

export function OrganizationPage() {
  const me = useMe()
  const { organization, team, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, changed, isDirty, edit, onSaved } = useEdits({
    name: organization.name,
    enforce_2fa: organization.enforce_2fa,
  })
  const save = useMutation({
    mutationFn: (body: typeof changed) => updateOrganization(organization.id, body),
    onSuccess: async (_, sent) => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      onSaved(sent)
      toast.success('Organisation settings saved')
    },
  })
  return (
    <>
      <PageHeader
        title="Organisation settings"
        description="An organisation holds your projects and the people who work on them."
      />
      <div className="flex flex-col gap-5">
        {!isAdmin && <Banner>Only administrators can change these settings.</Banner>}
        <Panel title="General">
          <div className="max-w-lg">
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
              <Switch
                label="Everyone needs a second factor"
                hint="Members without one must set it up before they can go on."
                checked={values.enforce_2fa}
                onChange={(enforce_2fa) => edit({ enforce_2fa })}
                disabled={!isAdmin || (!me.is_2fa_enabled && !values.enforce_2fa)}
              />
              {isAdmin && !me.is_2fa_enabled && (
                <p className="text-muted">
                  To ask it of others,{' '}
                  <Link
                    to="/project/$teamId/settings/security"
                    params={{ teamId: team.id }}
                    className="font-medium text-accent underline underline-offset-2"
                  >
                    set up your own second factor
                  </Link>{' '}
                  first.
                </p>
              )}
              {isAdmin && (
                <div>
                  <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
                    Save changes
                  </Button>
                </div>
              )}
            </Form>
          </div>
        </Panel>
        <RightsPanel />
        {isOwner && <DeletePanel />}
      </div>
    </>
  )
}

/** One domain in each line, as people write them. */
const toDomains = (text: string) => text.split(/[\s,;]+/).filter(Boolean)

/** What members may do. Apart from the name, so that each is saved for itself. */
function RightsPanel() {
  const { organization, isAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, changed, isDirty, edit, onSaved } = useEdits({
    members_can_create_projects: organization.members_can_create_projects,
    members_can_invite: organization.members_can_invite,
    members_can_use_personal_api_keys: organization.members_can_use_personal_api_keys,
    members_can_see_org_members: organization.members_can_see_org_members,
    allow_publicly_shared_resources: organization.allow_publicly_shared_resources,
    default_anonymize_ips: organization.default_anonymize_ips,
    domains: organization.allowed_domains.join('\n'),
  })
  const save = useMutation({
    mutationFn: ({ domains, ...rest }: typeof changed) =>
      updateOrganization(organization.id, {
        ...rest,
        ...(domains !== undefined && { allowed_domains: toDomains(domains) }),
      }),
    onSuccess: async (_, sent) => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      onSaved(sent)
      toast.success('Rights saved')
    },
  })
  const toggle = (name: Exclude<keyof typeof values, 'domains'>, label: string, hint: string) => (
    <Switch
      label={label}
      hint={hint}
      checked={values[name]}
      onChange={(checked) => edit({ [name]: checked })}
      disabled={!isAdmin}
    />
  )
  return (
    <Panel title="What members may do" description="Administrators and owners can always do all of this.">
      <div className="max-w-lg">
        <Form onSubmit={() => save.mutate(changed)} error={save.error}>
          <UnsavedGuard when={isDirty} />
          {toggle('members_can_create_projects', 'Create projects', 'Whoever creates one is its administrator.')}
          {toggle(
            'members_can_invite',
            'Invite people',
            'Only as members. Turning this off deletes the open invites that members have sent.',
          )}
          {toggle(
            'members_can_see_org_members',
            'See all members',
            'Without this they see themselves, and who is listed in a private project with them. Whoever may invite people still learns if an address belongs to a member.',
          )}
          {toggle(
            'members_can_use_personal_api_keys',
            'Use personal API keys',
            'Without this their keys are refused here. Only feature flags in server SDKs go on.',
          )}
          <hr className="border-line" />
          {toggle(
            'allow_publicly_shared_resources',
            'Links for people without an account',
            'For everybody, also administrators. Turning this off closes all links to dashboards, insights and recordings. They open again when you turn it on. Pages of surveys stay open.',
          )}
          {toggle(
            'default_anonymize_ips',
            'New projects drop IP addresses',
            'Projects that exist keep their own setting. Change it there.',
          )}
          <Field
            label="Only let in these e-mail domains"
            name="allowed_domains"
            hint="One in each line, such as example.com. Members with another address lose access at once, also owners. Empty means that every address may join. Invitations then only go out by e-mail: on a server that cannot send any, nobody has to prove that an address is theirs."
          >
            <TextArea
              rows={3}
              value={values.domains}
              onChange={(event) => edit({ domains: event.target.value })}
              disabled={!isAdmin}
            />
          </Field>
          {isAdmin && (
            <div>
              <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
                Save rights
              </Button>
            </div>
          )}
        </Form>
      </div>
    </Panel>
  )
}

function DeletePanel() {
  const { organization } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const remove = useMutation({
    mutationFn: () => deleteOrganization(organization.id),
    onSuccess: () => window.location.assign('/'),
  })
  return (
    <Panel title="Delete organisation">
      <p className="mb-3 max-w-xl text-muted">
        Deletes {organization.name}, all its projects and all their data. Members lose access at once.
      </p>
      <Button variant="danger" onClick={() => setOpen(true)}>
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
        The organisation and all its projects are gone for everyone at once, and events sent to them are lost. The data is
        deleted after 24 hours. Until then an administrator of the installation can bring it back, and after that nobody can.
      </ConfirmDialog>
    </Panel>
  )
}
