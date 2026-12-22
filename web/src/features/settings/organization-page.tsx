import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { meQuery } from '@/features/auth/api'

import { deleteOrganization, updateOrganization } from './api'

export function OrganizationPage() {
  const me = useMe()
  const { organization, team, isAdmin, isOwner } = useCurrentProject()
  const queryClient = useQueryClient()
  const [enforce, setEnforce] = useState(organization.enforce_2fa)
  const save = useMutation({
    mutationFn: ({ name }: { name: string }) => updateOrganization(organization.id, { name, enforce_2fa: enforce }),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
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
            <Form<{ name: string }> onSubmit={save.mutate} error={save.error}>
              <TextField
                label="Name"
                name="name"
                required
                maxLength={64}
                defaultValue={organization.name}
                disabled={!isAdmin}
              />
              <Switch
                label="Everyone needs a second factor"
                hint="Members without one must set it up before they can go on."
                checked={enforce}
                onChange={setEnforce}
                disabled={!isAdmin || (!me.is_2fa_enabled && !enforce)}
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
                  <Button type="submit" variant="primary" loading={save.isPending}>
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
        Every project of this organisation is deleted for everyone. This cannot be undone.
      </ConfirmDialog>
    </Panel>
  )
}
