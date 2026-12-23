import { useQuery, useQueryClient } from '@tanstack/react-query'
import type { ReactNode } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { meQuery } from '@/features/auth/api'
import { useEdits } from '@/lib/use-edits'

import { type EnvironmentChange, environmentQuery, type EnvironmentSettings, updateEnvironment } from './api'

/** For boxes with one value per line, as it is typed. */
export const toLines = (values: readonly string[]) => values.join('\n')
export const fromLines = (text: string) =>
  text
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)

interface EnvironmentPageProps {
  title: string
  description: string
  children: (settings: EnvironmentSettings, disabled: boolean) => ReactNode
}

/** A page about the environment in the address. */
export function EnvironmentPage({ title, description, children }: EnvironmentPageProps) {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(environmentQuery(team.id))
  return (
    <>
      <PageHeader title={title} description={description} />
      {settings.isPending && <LoadingState />}
      {settings.isError && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
      {settings.data && (
        <div key={team.id} className="flex flex-col gap-5">
          {!isProjectAdmin && <Banner>Only administrators can change these settings.</Banner>}
          {children(settings.data, !isProjectAdmin)}
        </div>
      )}
    </>
  )
}

interface EnvironmentFormProps<Values extends object> {
  title: string
  description?: string
  disabled: boolean
  /** The form shows this while nothing is edited. */
  saved: Values
  /** Gets only what was changed. */
  toChange: (changed: Partial<Values>) => EnvironmentChange
  /** Says why the values cannot be saved yet. */
  problem?: (values: Values) => string | undefined
  wide?: boolean
  children: (values: Values, edit: (next: Partial<Values>) => void) => ReactNode
}

/** Saves only what was changed, so that nothing of a colleague is undone. */
export function EnvironmentForm<Values extends object>({
  title,
  description,
  disabled,
  saved,
  toChange,
  problem,
  wide = false,
  children,
}: EnvironmentFormProps<Values>) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const { values, changed, isDirty, edit, onSaved } = useEdits(saved)
  const save = useMutation({
    mutationFn: (sent: Partial<Values>) => updateEnvironment(team.id, toChange(sent)),
    onSuccess: (next, sent) => {
      queryClient.setQueryData(environmentQuery(team.id).queryKey, next)
      onSaved(sent)
      void queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
      toast.success('Project settings saved')
    },
  })
  const unfinished = problem?.(values)
  return (
    <Panel title={title} description={description}>
      <div className={wide ? 'max-w-3xl' : 'max-w-lg'}>
        <Form onSubmit={() => save.mutate(changed)} error={save.error}>
          <UnsavedGuard when={isDirty} />
          <fieldset disabled={disabled} className="flex min-w-0 flex-col gap-4">
            <legend className="sr-only">{title}</legend>
            {children(values, edit)}
            {!disabled && (
              <div className="flex flex-wrap items-center gap-3">
                <Button
                  type="submit"
                  variant="primary"
                  loading={save.isPending}
                  disabled={!isDirty || unfinished !== undefined}
                >
                  Save changes
                </Button>
                {isDirty && unfinished !== undefined && <span className="text-muted">{unfinished}</span>}
              </div>
            )}
          </fieldset>
        </Form>
      </div>
    </Panel>
  )
}
