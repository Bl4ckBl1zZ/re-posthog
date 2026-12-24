import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'

import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { preflightQuery } from '@/features/auth/api'

import { Invites } from './invites'
import { Members } from './members'
import { RuleSwitch } from './organization-page'
import { Setting, SettingsPage } from './setting'

export function MembersPage() {
  const me = useMe()
  const { organization, team, isAdmin, canInvite } = useCurrentProject()
  const canMail = useQuery(preflightQuery).data?.email_service_available ?? true
  return (
    <SettingsPage title="Members">
      <Setting id="invites" description="People who were asked to join and have not done it yet.">
        <div className="flex flex-col gap-4">
          {!canMail && canInvite && (
            <Banner>This server cannot send e-mail. You get a link for each invite, which you pass on yourself.</Banner>
          )}
          <Invites />
        </div>
      </Setting>
      <Setting id="members" description={`Who belongs to ${organization.name}, and what they may do.`}>
        <Members />
      </Setting>
      <Setting id="enforce-2fa" description="Members without a second factor must set one up before they can go on.">
        <RuleSwitch rule="enforce_2fa" label="Enforce 2FA" blocked={!me.is_2fa_enabled && !organization.enforce_2fa} />
        {isAdmin && !me.is_2fa_enabled && !organization.enforce_2fa && (
          <p className="mt-2 text-muted">
            To ask it of others,{' '}
            <Link
              to="/project/$teamId/settings/account"
              params={{ teamId: team.id }}
              hash="2fa"
              className="font-medium text-accent underline underline-offset-2"
            >
              set up your own second factor
            </Link>{' '}
            first.
          </p>
        )}
      </Setting>
      <Setting id="invite-settings" description="What members may do. Administrators and owners can always do both.">
        <div className="flex flex-col gap-2">
          <RuleSwitch
            rule="members_can_invite"
            label={`Members can invite others to join ${organization.name}`}
            hint="Only as members. Turning this off deletes the open invites that members have sent."
          />
          <RuleSwitch
            rule="members_can_create_projects"
            label={`Members can create new projects in ${organization.name}`}
            hint="Whoever creates one is its administrator."
          />
        </div>
      </Setting>
    </SettingsPage>
  )
}
