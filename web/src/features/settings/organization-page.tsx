import { useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { TextField } from '@/components/field'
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
        {isOwner && <DeletePanel />}
      </div>
    </>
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
