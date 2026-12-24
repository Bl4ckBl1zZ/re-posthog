import { useIsMutating, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { ErrorState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'
import { meQuery } from '@/features/auth/api'
import { plural } from '@/lib/format'

import { createBackupCodes, disableTwoFactor, twoFactorQuery } from './api'
import { BackupCodes, ConfirmPassword, TWO_FACTOR, TwoFactorSetup } from './two-factor-setup'

/** Turned on, renewed and turned off here. Each step asks for the password. */
export function TwoFactor() {
  const { organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const status = useQuery(twoFactorQuery)
  const [open, setOpen] = useState<'setup' | 'disable' | 'codes' | null>(null)
  const refresh = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: twoFactorQuery.queryKey }),
      queryClient.invalidateQueries({ queryKey: meQuery.queryKey }),
    ])
    setOpen(null)
  }
  // Codes that the server has made already must not get lost.
  const isBusy = useIsMutating({ mutationKey: TWO_FACTOR }) > 0
  const disable = useMutation({
    mutationKey: TWO_FACTOR,
    mutationFn: disableTwoFactor,
    onSuccess: async () => {
      await refresh()
      toast.success('Second factor turned off')
    },
  })
  const renew = useMutation({
    mutationKey: TWO_FACTOR,
    mutationFn: createBackupCodes,
    gcTime: 0,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: twoFactorQuery.queryKey }),
  })
  return (
    <div className="flex flex-col items-start gap-3">
      {status.data && (
        <Badge {...(status.data.is_enabled && { tone: 'success' })}>{status.data.is_enabled ? '2FA enabled' : '2FA not enabled'}</Badge>
      )}
      {status.isPending && <Skeleton className="h-8 w-40" />}
      {status.isError && <ErrorState error={status.error} onRetry={() => void status.refetch()} />}
      {status.data && !status.data.is_enabled && (
        <Button variant="primary" onClick={() => setOpen('setup')}>
          Set up second factor
        </Button>
      )}
      {status.data?.is_enabled && (
        <div className="flex flex-col gap-3">
          <p>{plural(status.data.backup_codes_remaining, 'backup code')} left.</p>
          <div className="flex flex-wrap gap-2">
            <Button
              onClick={() => {
                renew.reset()
                setOpen('codes')
              }}
            >
              Make new backup codes
            </Button>
            {!organization.enforce_2fa && (
              <Button
                variant="danger"
                onClick={() => {
                  disable.reset()
                  setOpen('disable')
                }}
              >
                Turn off
              </Button>
            )}
          </div>
          {organization.enforce_2fa && (
            <p className="text-muted">{organization.name} requires a second factor, so it cannot be turned off.</p>
          )}
        </div>
      )}

      <Dialog
        open={open === 'setup'}
        // The factor may be on already when someone closes this at the backup codes.
        onOpenChange={(next) => !next && void refresh()}
        title="Set up second factor"
        sticky
        closable={!isBusy}
      >
        <TwoFactorSetup onDone={() => void refresh()} />
      </Dialog>
      <Dialog
        open={open === 'codes'}
        onOpenChange={(next) => !next && setOpen(null)}
        title="New backup codes"
        {...(!renew.data && { description: 'Your old codes stop working.' })}
        sticky
        closable={!isBusy}
      >
        {renew.data ? (
          <BackupCodes codes={renew.data.backup_codes} onDone={() => setOpen(null)} />
        ) : (
          <ConfirmPassword
            label="Make new codes"
            onConfirm={renew.mutate}
            pending={renew.isPending}
            error={renew.error}
          />
        )}
      </Dialog>
      <Dialog
        open={open === 'disable'}
        onOpenChange={(next) => !next && setOpen(null)}
        title="Turn off the second factor?"
        description="Your password alone is then enough to sign in. Your backup codes stop working."
      >
        <ConfirmPassword
          label="Turn off second factor"
          onConfirm={disable.mutate}
          pending={disable.isPending}
          error={disable.error}
        />
      </Dialog>
    </div>
  )
}
