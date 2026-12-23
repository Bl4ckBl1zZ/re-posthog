import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { useSignOut } from '@/app/account-menu'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { RadioGroup } from '@/components/radio-group'
import { ErrorState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { plural } from '@/lib/format'

import { checkReset, completeReset, meQuery, resetInfoQuery, type ResetInfo, type ResetResult } from './api'
import { AuthLayout, TEXT_LINK } from './layout'
import { NewPasswordField } from './new-password'

const hasCode = (error: Error | null, code: string): error is ApiError => error instanceof ApiError && error.code === code

const backToLogin = (
  <Link to="/login" className={TEXT_LINK}>
    Back to sign in
  </Link>
)

function DeadLink() {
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

export function ResetPage() {
  const { token } = getRouteApi('/reset/$token').useParams()
  const queryClient = useQueryClient()
  const query = resetInfoQuery(token)
  const info = useQuery(query)
  const [done, setDone] = useState<ResetResult | null>(null)
  if (done) return <Done result={done} />
  if (hasCode(info.error, 'invalid_token')) return <DeadLink />
  if (info.error && !info.data) {
    return (
      <AuthLayout title="Choose a new password">
        <ErrorState error={info.error} onRetry={() => void info.refetch()} />
      </AuthLayout>
    )
  }
  if (!info.data) {
    return (
      <AuthLayout title="Choose a new password">
        <Skeleton className="h-32 w-full" />
      </AuthLayout>
    )
  }
  const onDone = (result: ResetResult) => {
    // All sessions of this account have ended, and somebody else may be signed in here.
    queryClient.removeQueries({ queryKey: meQuery.queryKey })
    setDone(result)
  }
  const onStale = (next: ResetInfo) => queryClient.setQueryData(query.queryKey, next)
  return <ResetForm token={token} info={info.data} onStale={onStale} onDone={onDone} />
}

interface ResetFormProps {
  token: string
  info: ResetInfo
  /** The account has changed since the page was opened. */
  onStale: (info: ResetInfo) => void
  onDone: (result: ResetResult) => void
}

type Answer = 'remove' | 'keep'

/** What the questions are about. When it changes, they are asked again. */
const contentOf = ({ api_keys, organizations }: ResetInfo) =>
  JSON.stringify([api_keys.map((key) => [key.label, key.mask_value, key.created_at]), organizations.map(({ id }) => id)])

function ResetForm({ token, info, onStale, onDone }: ResetFormProps) {
  const [keys, setKeys] = useState<Answer>()
  const [places, setPlaces] = useState<Record<string, 'leave' | 'stay'>>({})
  const [hasChanged, setHasChanged] = useState(false)
  const complete = useMutation({
    mutationFn: async (body: Parameters<typeof completeReset>[0]) => {
      // The answers are only about what was on the screen.
      const now = await checkReset(token)
      if (contentOf(now) !== contentOf(info)) return now
      return completeReset(body)
    },
    onSuccess: (answer) => {
      if (!('email' in answer)) return onDone(answer)
      setKeys(undefined)
      setPlaces({})
      setHasChanged(true)
      onStale(answer)
    },
  })
  if (hasCode(complete.error, 'invalid_token')) return <DeadLink />
  const needsCode = info.needs_code || hasCode(complete.error, '2fa_required')
  // The link is what the server calls `token`, but this is about the code.
  const error = hasCode(complete.error, '2fa_invalid')
    ? new ApiError(400, '2fa_invalid', complete.error.detail, 'code')
    : complete.error
  const asksForKeys = !info.removes_api_keys && info.api_keys.length > 0
  const asksForPlaces = !info.is_email_verified && info.organizations.length > 0
  const byAdmin = [info.removes_second_factor && 'second factor', info.removes_api_keys && 'API keys'].filter(Boolean)
  return (
    <AuthLayout title="Choose a new password" description={`For ${info.email}. You are signed out everywhere else.`}>
      <Form<{ password: string; code?: string }>
        error={error}
        onSubmit={({ password, code }) =>
          complete.mutate({
            token,
            password,
            ...(needsCode && code !== undefined && { code: code.replaceAll(/\s/g, '') }),
            ...(asksForKeys && keys !== undefined && { remove_api_keys: keys === 'remove' }),
            leave_organizations: asksForPlaces ? info.organizations.map(({ id }) => id).filter((id) => places[id] === 'leave') : [],
          })
        }
      >
        {byAdmin.length > 0 && (
          <Banner>An administrator chose that this also removes your {byAdmin.join(' and your ')}.</Banner>
        )}
        <NewPasswordField label="New password" />
        {needsCode && (
          <TextField
            label="Code"
            name="code"
            required
            mono
            autoComplete="one-time-code"
            hint="The 6 digits of your authenticator app, or a backup code. It shows that the account is yours."
          />
        )}
        {(asksForKeys || asksForPlaces) && (
          <Banner tone="warning">
            {info.is_email_verified
              ? 'These API keys keep working after a new password. Remove them if you do not know them all.'
              : 'Nobody has confirmed this e-mail address before. Someone else may have made the account and prepared it. Look at what is there.'}
          </Banner>
        )}
        {hasChanged && <Banner tone="warning">The account has changed in the meantime. Look at it again. Nothing was sent.</Banner>}
        {asksForKeys && (
          <section key={`keys ${contentOf(info)}`} aria-label="API keys" className="flex flex-col gap-3">
            <ul className="flex flex-col divide-y divide-line rounded-md border border-line">
              {info.api_keys.map((key, index) => (
                <li key={index} className="px-3 py-2">
                  <div className="font-medium wrap-anywhere">{key.label}</div>
                  <div className="text-xs text-muted">
                    <code className="font-mono">{key.mask_value}</code>, made <TimeAgo value={key.created_at} />,{' '}
                    {key.last_used_at ? (
                      <>
                        used <TimeAgo value={key.last_used_at} />
                      </>
                    ) : (
                      'never used'
                    )}
                  </div>
                </li>
              ))}
            </ul>
            <RadioGroup<Answer>
              name="remove_api_keys"
              label={`Do you know ${info.api_keys.length === 1 ? 'this API key' : 'all of these API keys'}?`}
              required
              onChange={setKeys}
              options={[
                {
                  value: 'remove',
                  label: 'No, or not sure: remove them',
                  hint: 'Whoever has such a key can read and change your data, also with a new password.',
                },
                { value: 'keep', label: 'Yes: keep them', hint: 'Choose this only if you made every one of them.' },
              ]}
            />
          </section>
        )}
        {asksForPlaces && (
          <section key={`places ${contentOf(info)}`} aria-label="Organisations" className="flex flex-col gap-4">
            {info.organizations.map(({ id, name, joined_at }) => (
              <RadioGroup<'leave' | 'stay'>
                key={id}
                name={`organization-${id}`}
                label={`Do you belong to ${name}?`}
                required
                onChange={(answer) => setPlaces((before) => ({ ...before, [id]: answer }))}
                options={[
                  { value: 'leave', label: 'No: leave it', hint: 'Others in it could see what you do there.' },
                  { value: 'stay', label: 'Yes: stay', hint: <>Member since <TimeAgo value={joined_at} /></> },
                ]}
              />
            ))}
          </section>
        )}
        <Button type="submit" variant="primary" loading={complete.isPending}>
          Change password
        </Button>
      </Form>
    </AuthLayout>
  )
}

function Done({ result }: { result: ResetResult }) {
  const other = useQuery({ ...meQuery, retry: false }).data
  const leave = useSignOut()
  const { removed_api_keys: keys, removed_second_factor, left_organizations: left } = result
  const also = [
    keys > 0 && `${plural(keys, 'API key')} removed.`,
    removed_second_factor && 'The second factor is off. Set up a new one after you sign in.',
    left > 0 && `You left ${plural(left, 'organisation')}.`,
  ].filter((line) => line !== false)
  return (
    <AuthLayout title="Password changed" description="Sign in with your new password.">
      <div className="flex flex-col gap-4">
        {also.length > 0 && (
          <ul className="list-disc pl-5">
            {also.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        )}
        {other ? (
          <>
            <p>In this browser {other.email} is signed in.</p>
            <Button variant="primary" onClick={() => leave.mutate(undefined)} loading={leave.isPending}>
              Sign out to use the new password
            </Button>
          </>
        ) : (
          <LinkButton to="/login" variant="primary">
            Go to sign in
          </LinkButton>
        )}
      </div>
    </AuthLayout>
  )
}
