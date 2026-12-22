import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate, useRouter } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { useSignOut } from '@/app/account-menu'
import { useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { Skeleton } from '@/components/states'
import { createProject } from '@/features/settings/api'
import { TwoFactorSetup } from '@/features/settings/two-factor-setup'

import {
  acceptInvite,
  completeReset,
  displayName,
  type Invite,
  inviteQuery,
  LEVELS,
  meQuery,
  preflightQuery,
  requestReset,
  setCurrentOrganization,
  signUp,
} from './api'
import { AuthLayout, TEXT_LINK } from './layout'
import { NewPasswordField } from './new-password'
import { safeNext } from './routes'
import { SignIn } from './sign-in'

/** Starts the app for the person who just signed in, with nothing left of anyone before. */
function useEnter() {
  const queryClient = useQueryClient()
  const router = useRouter()
  return (next?: string) => {
    queryClient.clear()
    router.history.push(safeNext(next) ?? '/')
  }
}

const isInvalidLink = (error: Error | null) => error instanceof ApiError && error.status >= 400 && error.status < 500

export function LoginPage() {
  const { next } = getRouteApi('/login').useSearch()
  const enter = useEnter()
  return (
    <SignIn onDone={() => enter(next)}>
      {({ step, form, description, restart }) => (
        <AuthLayout
          key={step}
          title={step === 'code' ? 'Enter your code' : 'Sign in'}
          description={description}
          footer={
            step === 'code' ? (
              <button type="button" className={TEXT_LINK} onClick={restart}>
                Use another account
              </button>
            ) : (
              <Link to="/reset" className={TEXT_LINK}>
                Forgot your password?
              </Link>
            )
          }
        >
          {form}
        </AuthLayout>
      )}
    </SignIn>
  )
}

export function SetupPage() {
  const enter = useEnter()
  const preflight = useQuery(preflightQuery)
  const create = useMutation({ mutationFn: signUp, onSuccess: () => enter('/settings/install') })
  if (preflight.data?.initiated) {
    return (
      <AuthLayout title="Already set up" description="This server has an account. Ask its owner for an invite.">
        <LinkButton to="/login" variant="primary">
          Go to sign in
        </LinkButton>
      </AuthLayout>
    )
  }
  return (
    <AuthLayout
      title="Set up this server"
      description="Make the first account. It owns the organisation and can invite others."
    >
      <Form<Parameters<typeof signUp>[0]> onSubmit={create.mutate} error={create.error}>
        <TextField label="Your name" name="name" required autoFocus autoComplete="name" />
        <TextField label="E-mail" name="email" type="email" required autoComplete="username" />
        <NewPasswordField />
        <TextField
          label="Organisation"
          name="organization_name"
          required
          maxLength={64}
          autoComplete="organization"
          hint="Your company or team"
        />
        <TextField
          label="First project"
          name="project_name"
          required
          maxLength={64}
          autoComplete="off"
          hint="Usually one app or website. You can change both names later."
        />
        <Button type="submit" variant="primary" loading={create.isPending}>
          Create account
        </Button>
      </Form>
    </AuthLayout>
  )
}

const backToLogin = (
  <Link to="/login" className={TEXT_LINK}>
    Back to sign in
  </Link>
)

export function RequestResetPage() {
  const preflight = useQuery(preflightQuery)
  const request = useMutation({ mutationFn: ({ email }: { email: string }) => requestReset(email) })
  if (request.isSuccess) {
    return (
      <AuthLayout title="Check your e-mail" footer={backToLogin}>
        <p>If an account uses this address, a link to choose a new password is on its way.</p>
      </AuthLayout>
    )
  }
  return (
    <AuthLayout title="Reset your password" footer={backToLogin}>
      {preflight.data?.email_service_available === false ? (
        <Banner tone="warning">This server cannot send e-mail. Ask an administrator for a reset link.</Banner>
      ) : (
        <Form<{ email: string }> onSubmit={request.mutate} error={request.error}>
          <TextField label="E-mail" name="email" type="email" required autoFocus autoComplete="username" />
          <Button type="submit" variant="primary" loading={request.isPending}>
            Send link
          </Button>
        </Form>
      )}
    </AuthLayout>
  )
}

export function ResetPage() {
  const { token } = getRouteApi('/reset/$token').useParams()
  const complete = useMutation({
    mutationFn: ({ password }: { password: string }) => completeReset({ token, password }),
  })
  // The link itself is only checked together with the new password.
  if (complete.error instanceof ApiError && complete.error.attr === 'token') {
    return (
      <AuthLayout
        title="This link does not work"
        description="It has expired or was used before. Reset links work once."
        footer={backToLogin}
      >
        <LinkButton to="/reset" variant="primary">
          Get a new link
        </LinkButton>
      </AuthLayout>
    )
  }
  if (complete.isSuccess) {
    return (
      <AuthLayout title="Password changed" description="Sign in with your new password.">
        <LinkButton to="/login" variant="primary">
          Go to sign in
        </LinkButton>
      </AuthLayout>
    )
  }
  return (
    <AuthLayout title="Choose a new password">
      <Form<{ password: string }> onSubmit={complete.mutate} error={complete.error}>
        <NewPasswordField label="New password" />
        <Button type="submit" variant="primary" loading={complete.isPending}>
          Change password
        </Button>
      </Form>
    </AuthLayout>
  )
}

export function InvitePage() {
  const { token } = getRouteApi('/signup/$token').useParams()
  const invite = useQuery(inviteQuery(token))
  const me = useQuery(meQuery)
  if (isInvalidLink(invite.error)) {
    return (
      <AuthLayout title="This invite does not work" footer={backToLogin}>
        <p className="text-muted">It has expired or was used before. Ask the person who invited you for a new one.</p>
      </AuthLayout>
    )
  }
  if (invite.error) {
    return (
      <AuthLayout title="Invite">
        <Banner tone="danger">{invite.error.message}</Banner>
      </AuthLayout>
    )
  }
  if (!invite.data || me.isPending) {
    return (
      <AuthLayout title="Invite">
        <Skeleton className="h-32 w-full" />
      </AuthLayout>
    )
  }
  if (me.data) {
    return <JoinSignedIn token={token} invite={invite.data} name={displayName(me.data)} email={me.data.email} />
  }
  if (invite.data.has_account) {
    return (
      <AuthLayout
        title={`Join ${invite.data.organization_name}`}
        description={`${invite.data.target_email} has an account here. Sign in with it to join.`}
      >
        <LinkButton to="/login" search={{ next: `/signup/${token}` }} variant="primary">
          Sign in
        </LinkButton>
      </AuthLayout>
    )
  }
  return <JoinNew token={token} invite={invite.data} />
}

function JoinNew({ token, invite }: { token: string; invite: Invite }) {
  const enter = useEnter()
  const accept = useMutation({
    mutationFn: (body: { name: string; password: string }) => acceptInvite(token, body),
    onSuccess: () => enter(),
  })
  return (
    <AuthLayout
      title={`Join ${invite.organization_name}`}
      footer={
        <>
          Have an account?{' '}
          <Link to="/login" search={{ next: `/signup/${token}` }} className={TEXT_LINK}>
            Sign in first
          </Link>
        </>
      }
    >
      <Form<{ name: string; password: string }> onSubmit={accept.mutate} error={accept.error}>
        <TextField label="E-mail" type="email" value={invite.target_email} readOnly autoComplete="username" />
        <TextField label="Your name" name="name" required autoFocus autoComplete="name" />
        <NewPasswordField />
        <Button type="submit" variant="primary" loading={accept.isPending}>
          Create account and join
        </Button>
      </Form>
    </AuthLayout>
  )
}

function JoinSignedIn({ token, invite, name, email }: { token: string; invite: Invite; name: string; email: string }) {
  const enter = useEnter()
  const leave = useSignOut()
  const accept = useMutation({ mutationFn: () => acceptInvite(token), onSuccess: () => enter() })
  const signOutFirst = () => leave.mutate(`/signup/${token}`)
  if (email.toLowerCase() !== invite.target_email.toLowerCase()) {
    return (
      <AuthLayout
        title={`Join ${invite.organization_name}`}
        description={`This invite is for ${invite.target_email}. You are signed in as ${name} (${email}).`}
        footer={
          <Link to="/" className={TEXT_LINK}>
            Stay signed in
          </Link>
        }
      >
        <Button variant="primary" onClick={signOutFirst} loading={leave.isPending}>
          Sign out to use the invite
        </Button>
      </AuthLayout>
    )
  }
  return (
    <AuthLayout
      title={`Join ${invite.organization_name}`}
      description={`You are signed in as ${name} (${email}).`}
      footer={
        <button type="button" className={TEXT_LINK} onClick={signOutFirst}>
          Sign out to use another account
        </button>
      }
    >
      <Form onSubmit={() => accept.mutate()} error={accept.error}>
        <Button type="submit" variant="primary" loading={accept.isPending}>
          Join
        </Button>
      </Form>
    </AuthLayout>
  )
}

/** The way on for someone who cannot do anything in the organisation that is open. */
function OtherOrganization() {
  const me = useMe()
  const enter = useEnter()
  const change = useMutation({ mutationFn: setCurrentOrganization, onSuccess: () => enter() })
  const others = me.organizations.filter(({ id }) => id !== me.organization?.id)
  if (others.length === 0) return null
  return (
    <div className="mt-6 flex flex-col gap-2 border-t border-line pt-4">
      <Field label="Or use another organisation">
        <Select
          options={others.map(({ id, name }) => ({ value: id, label: name }))}
          placeholder="Choose"
          onChange={change.mutate}
        />
      </Field>
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
    </div>
  )
}

/** Shown when the organisation asks for a second factor and this person has none. */
export function RequiredTwoFactorPage() {
  const enter = useEnter()
  const leave = useSignOut()
  return (
    <AuthLayout
      title="Protect your account"
      description="Your organisation asks everyone to use a second factor."
      footer={
        <button type="button" className={TEXT_LINK} onClick={() => leave.mutate(undefined)}>
          Sign out
        </button>
      }
    >
      <TwoFactorSetup onDone={() => enter()} />
      <OtherOrganization />
    </AuthLayout>
  )
}

export function NewProjectPage() {
  const me = useMe()
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const { organization } = me
  const create = useMutation({
    mutationFn: ({ name }: { name: string }) => createProject(organization?.id ?? '', name),
    onSuccess: async (project) => {
      await queryClient.fetchQuery({ ...meQuery, staleTime: 0 })
      await navigate({ to: '/project/$teamId/settings/install', params: { teamId: project.environments[0]?.id ?? project.id } })
    },
  })
  const allowed = (organization?.membership_level ?? 0) >= LEVELS.admin
  const back = me.team && (
    <Link to="/" className={TEXT_LINK}>
      Cancel
    </Link>
  )
  if (!organization || !allowed) {
    return (
      <AuthLayout
        title="No project yet"
        description={
          organization
            ? `You have no access to a project in ${organization.name}. Ask an administrator for access.`
            : 'You do not belong to an organisation. Ask for an invite.'
        }
        footer={back}
      >
        <SignOutButton />
        <OtherOrganization />
      </AuthLayout>
    )
  }
  return (
    <AuthLayout
      title="New project"
      description={`A project in ${organization.name} has its own events, people and settings. Most apps need one.`}
      footer={back}
    >
      <Form<{ name: string }> onSubmit={create.mutate} error={create.error}>
        <TextField label="Name" name="name" required autoFocus maxLength={64} autoComplete="off" />
        <Button type="submit" variant="primary" loading={create.isPending}>
          Create project
        </Button>
      </Form>
      {!me.team && <OtherOrganization />}
    </AuthLayout>
  )
}

function SignOutButton() {
  const leave = useSignOut()
  return (
    <Button onClick={() => leave.mutate(undefined)} loading={leave.isPending}>
      Sign out
    </Button>
  )
}
