import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { DialogActions, Dialog } from '@/components/dialog'
import { Field, TextArea } from '@/components/field'
import { LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'

import type { Condition } from './api'
import { ConditionsEditor } from './conditions'
import { everybody, findProblems, newForm } from './model'
import { useFlagDefaults, useSettingsChange } from './project-settings'

const MESSAGE =
  'These changes will immediately affect users matching the release conditions. Please ensure you understand the consequences before proceeding.'

/** What the project wants for all of its flags. Switches save at once, texts and conditions with their button. */
export function FlagSettingsDialog({ onClose }: { onClose: () => void }) {
  const { team, isProjectAdmin } = useCurrentProject()
  const { defaults, settings, error } = useFlagDefaults(team.id)
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title="Feature flag settings">
      {settings ? (
        <Content
          key={JSON.stringify(settings.default_release_conditions)}
          teamId={team.id}
          canEdit={isProjectAdmin}
          defaults={defaults}
          stored={storedConditions(settings)}
          onClose={onClose}
        />
      ) : error ? (
        <Banner tone="danger">{error.message}</Banner>
      ) : (
        <LoadingState />
      )}
    </Dialog>
  )
}

interface Stored {
  enabled: boolean
  groups: Condition[]
}
function storedConditions(settings: Record<string, unknown>): Stored {
  const stored = settings.default_release_conditions as { enabled?: boolean; default_groups?: Condition[] } | null | undefined
  return { enabled: stored?.enabled === true, groups: Array.isArray(stored?.default_groups) ? stored.default_groups : [] }
}

interface ContentProps {
  teamId: number
  canEdit: boolean
  defaults: ReturnType<typeof useFlagDefaults>['defaults']
  stored: Stored
  onClose: () => void
}

function Content({ teamId, canEdit, defaults, stored, onClose }: ContentProps) {
  const change = useSettingsChange(teamId)
  const [message, setMessage] = useState(defaults.message)
  const [release, setRelease] = useState(stored)
  const isChanged = JSON.stringify(release) !== JSON.stringify(stored)
  const save = (settings: Record<string, unknown>) =>
    change.mutate(settings, { onSuccess: () => toast.success('Settings saved') })
  const problems = findProblems({ ...newForm(), key: 'x', conditions: release.groups }).conditions
  const wrong = Object.values(problems)[0]
  return (
    <div className="flex flex-col gap-4">
      {!canEdit && <Banner>Only admins of the project can change these settings.</Banner>}
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
      <Switch
        label="Enable flag persistence by default"
        hint="New flags keep their result when somebody signs in."
        checked={defaults.persist}
        disabled={!canEdit || change.isPending}
        onChange={(persist) => save({ flags_persistence_default: persist })}
      />
      <Switch
        label="Require confirmation for feature flag changes"
        checked={defaults.confirm}
        disabled={!canEdit || change.isPending}
        onChange={(confirm) => save({ feature_flag_confirmation_enabled: confirm })}
      />
      {defaults.confirm && (
        <div className="flex flex-col items-start gap-2 pl-10">
          <div className="w-full">
            <Field label="Custom confirmation message">
              <TextArea
                rows={3}
                maxLength={500}
                placeholder={`Optional custom message. Default: “${MESSAGE}”`}
                value={message}
                disabled={!canEdit}
                onChange={(event) => setMessage(event.target.value)}
              />
            </Field>
          </div>
          <Button
            variant="primary"
            loading={change.isPending}
            disabled={!canEdit || message.trim() === defaults.message}
            onClick={() => save({ feature_flag_confirmation_message: message.trim() === '' ? null : message.trim() })}
          >
            Save message
          </Button>
        </div>
      )}
      <Switch
        label="Apply default release conditions to new flags"
        checked={release.enabled}
        disabled={!canEdit}
        onChange={(enabled) => setRelease({ enabled, groups: enabled && release.groups.length === 0 ? [everybody()] : release.groups })}
      />
      {release.enabled && (
        <div className="flex flex-col gap-3 pl-10">
          <p className="text-muted">
            These conditions will be pre-populated when creating any new feature flag. Users can still modify them during flag
            creation.
          </p>
          <ConditionsEditor
            teamId={teamId}
            conditions={release.groups}
            onChange={(groups) => setRelease({ ...release, groups })}
            groupType={null}
            problems={problems}
            readOnly={!canEdit}
          />
        </div>
      )}
      {isChanged && (
        <div className="flex items-center gap-2">
          <Button
            variant="primary"
            loading={change.isPending}
            disabledReason={wrong}
            onClick={() => save({ default_release_conditions: { enabled: release.enabled, default_groups: release.groups } })}
          >
            Save changes
          </Button>
          <Button onClick={() => setRelease(stored)}>Discard changes</Button>
        </div>
      )}
      <DialogActions>
        <Button onClick={onClose}>Done</Button>
      </DialogActions>
    </div>
  )
}

export { MESSAGE as DEFAULT_MESSAGE }
