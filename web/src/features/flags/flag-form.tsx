import { Link } from '@tanstack/react-router'
import {
  Braces,
  Brackets,
  ChevronDown,
  ChevronRight,
  CodeXml,
  Laptop,
  Shuffle,
  ToggleRight,
  Trash2,
  TriangleAlert,
} from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { ApiError } from '@/api/request'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { Checkbox, Switch } from '@/components/switch'
import { useProjectTags } from '@/components/tag-editor'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useSettled } from '@/lib/use-settled'

import { type DependentFlag, type FeatureFlag, type FlagChange, useDependentFlags, useFlagWithKey } from './api'
import { AskDialog } from './ask-dialog'
import { useOtherProjects } from './bulk'
import { type CardOption, Cards } from './cards'
import { CodeFor } from './code'
import { ConditionsEditor } from './conditions'
import { JsonField } from './json-field'
import { describeChanges, findProblems, type FlagForm, hasProblems, HIDDEN, type Kind, reachesAll, toChange } from './model'
import { useFlagDefaults } from './project-settings'
import { DEFAULT_MESSAGE } from './settings-dialog'
import { VariantsEditor } from './variants'

const KINDS: CardOption<Kind>[] = [
  { value: 'boolean', label: 'Boolean', icon: <ToggleRight size={16} aria-hidden />, description: 'Release toggle with an optional static payload' },
  { value: 'variants', label: 'Multivariate', icon: <Shuffle size={16} aria-hidden />, description: 'Multiple variants with rollout percentages (A/B/n test)' },
  { value: 'config', label: 'Remote config', icon: <Braces size={16} aria-hidden />, description: 'Single payload without feature flag logic' },
]
const ABOUT_KIND: Record<Kind, string> = {
  boolean: 'Returns true or false based on the release conditions. You can attach a JSON payload that comes with true.',
  variants: 'When the release conditions match, returns the key of one variant by the rollout percentages. Each variant can have a JSON payload.',
  config: 'Returns a JSON payload directly, without release conditions.',
}
export const RUNTIMES = [
  { value: 'all', label: 'Both client and server', description: 'Single-user apps + multi-user systems' },
  { value: 'client', label: 'Client-side only', description: 'Single-user apps (mobile, desktop, embedded)' },
  { value: 'server', label: 'Server-side only', description: 'Multi-user systems in trusted environments' },
] as const
type MatchBy = 'properties' | 'device'

interface FlagEditorProps {
  teamId: number
  initial: FlagForm
  /** The flag that is changed. Without it, a new one is made. */
  flag?: FeatureFlag
  back: ReactNode
  onSave: (change: FlagChange, alsoIn: number[]) => void
  pending: boolean
  error: Error | null
  /** After saving, leaving loses nothing. */
  saved: boolean
  cancel: ReactNode
  /** Open the options that are closed at the start. */
  showAdvanced?: boolean
}

export function FlagEditor({ teamId, initial, flag, back, onSave, pending, error, saved, cancel, showAdvanced = false }: FlagEditorProps) {
  const [form, setForm] = useState(initial)
  const [tried, setTried] = useState(false)
  const [alsoIn, setAlsoIn] = useState<string[]>([])
  const [isAdvanced, setAdvanced] = useState(showAdvanced)
  const [hasPayload, setHasPayload] = useState(initial.payload.trim() !== '')
  const [showCode, setShowCode] = useState(false)
  const [asking, setAsking] = useState<'key' | 'save' | null>(null)
  const [bucketing, setBucketing] = useState<MatchBy | null>(null)
  const [resetting, setResetting] = useState(false)
  const edit = (next: Partial<FlagForm>) => setForm((before) => ({ ...before, ...next }))
  const { others } = useOtherProjects()
  const tags = useProjectTags(teamId)
  const { defaults } = useFlagDefaults(teamId)
  const isDisabling = flag !== undefined && flag.active && !form.active
  const dependents = useDependentFlags(teamId, flag?.id, isDisabling)

  const key = form.key.trim()
  const settledKey = useSettled(key)
  const known = useFlagWithKey(teamId, settledKey).data
  const taken = known && known.id !== flag?.id && settledKey === key ? known : undefined
  const isRenamed = flag !== undefined && key !== '' && key !== flag.key

  const found = findProblems(form)
  const problems = tried ? found : { conditions: {}, variants: {} }
  const isDirty = JSON.stringify(form) !== JSON.stringify(initial)
  const keyError = error instanceof ApiError && error.attr === 'key' ? error.message : undefined
  const experiment = flag?.experiment_set_metadata.find(({ running }) => running)
  const isSecret = flag?.has_encrypted_payloads === true && form.payload === HIDDEN
  const noGroups = (flag?.features.length ?? 0) > 0 ? 'A flag of an early access feature is for users.' : undefined

  const changes = flag ? describeChanges(initial, form) : []
  const goesLive = flag !== undefined && reachesAll(form) && !reachesAll(initial)
  const blocking = isDisabling ? (dependents.data ?? []) : []
  const mustAsk = flag !== undefined && changes.length > 0 && (defaults.confirm || goesLive || blocking.length > 0)
  const save = () => {
    setAsking(null)
    onSave(toChange(form, flag), alsoIn.map(Number))
  }

  const byDevice = form.bucketing === 'device_id'
  const matchBy = (next: MatchBy) => {
    if (next === 'properties') return edit({ bucketing: 'distinct_id' })
    // A device has no group, and is the same before and after signing in.
    const conditions = form.conditions.map((condition) => ({
      ...condition,
      aggregation_group_type_index: null,
      properties: condition.properties.filter(({ type }) => type !== 'group'),
    }))
    edit({ bucketing: 'device_id', persist: false, groupType: null, conditions })
  }

  return (
    <>
      <SceneHeader
        name={flag ? flag.key : 'New feature flag'}
        back={back}
        actions={
          <>
            {tried && hasProblems(found) && (
              <span role="alert" className="text-danger">
                Something is missing or wrong.
              </span>
            )}
            {cancel}
            <Button type="submit" form="feature-flag" variant="primary" loading={pending} disabled={!!flag && !isDirty && !flag.broken}>
              Save
            </Button>
          </>
        }
      />
      <form
        noValidate
        id="feature-flag"
        aria-label={flag ? 'Edit flag' : 'New flag'}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault()
          // Dialogs of this form are inside of it for React.
          if (event.target !== event.currentTarget) return
          setTried(true)
          if (pending || hasProblems(found) || (taken && taken.key === key)) return
          if (isRenamed) setAsking('key')
          else if (mustAsk) setAsking('save')
          else save()
        }}
      >
        <UnsavedGuard when={isDirty && !saved} />
        {error && !keyError && <Banner tone="danger">{error.message}</Banner>}
        {flag?.broken && (
          <Banner tone="warning">The stored conditions of this flag cannot be read. Saving replaces them with what is below.</Banner>
        )}
        <div className="flex flex-wrap items-start gap-4">
          <div className="flex min-w-72 flex-1 flex-col gap-4">
            <section aria-label="About" className="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4">
              <TextField
                label="Flag key"
                mono
                autoComplete="off"
                autoCapitalize="off"
                spellCheck={false}
                placeholder="Enter a unique key - e.g. new-landing-page, betaFeature, ab_test_1"
                value={form.key}
                onValueChange={(next) => edit({ key: next.replace(/\s/g, '-') })}
                hint={
                  taken || isRenamed ? (
                    <span className="flex flex-col gap-1" aria-live="polite">
                      {taken && <TakenKey teamId={teamId} flag={taken} isSame={taken.key === key} />}
                      {isRenamed && (
                        <span>
                          <b>Warning!</b> Changing this key will break any existing code that references it, such as{' '}
                          <code>getFeatureFlag('{flag.key}')</code>.
                        </span>
                      )}
                    </span>
                  ) : (
                    'Unique identifier used in your code.'
                  )
                }
                error={problems.key ?? keyError}
              />
              <Field label="Description">
                <TextArea
                  rows={3}
                  placeholder="(Optional) A description of the feature flag for your reference."
                  value={form.name}
                  onChange={(event) => edit({ name: event.target.value })}
                />
              </Field>
              <div className="border-t border-line pt-4">
                <Switch
                  label="Enabled"
                  hint="When disabled, all SDKs return false without checking release conditions."
                  checked={form.active}
                  onChange={(active) => edit({ active })}
                />
              </div>
              {!flag && others.length > 0 && (
                <div className="border-t border-line pt-4">
                  <Field
                    label={
                      <>
                        Also create in these projects <span className="font-normal text-muted">(optional)</span>
                      </>
                    }
                    hint="The flag is created here, then copied to each of them. A flag that has this key there is overwritten."
                  >
                    <MultiCombobox aria-label="Also create in these projects" placeholder="Select projects" options={others} values={alsoIn} onChange={setAlsoIn} />
                  </Field>
                </div>
              )}
            </section>
            <Collapsible
              title="Advanced options"
              description="Tags, runtime settings, and persistence."
              isOpen={isAdvanced}
              onToggle={() => setAdvanced(!isAdvanced)}
            >
              <Field label="Tags">
                <MultiCombobox
                  allowCustom
                  aria-label="Tags"
                  placeholder="Add a tag"
                  options={(tags.data ?? []).map((tag) => ({ value: tag, label: tag }))}
                  values={form.tags}
                  onChange={(next) => edit({ tags: next })}
                />
              </Field>
              <Field label="Evaluation runtime" hint="Control whether this flag evaluates on client, server, or both.">
                <Select options={RUNTIMES} value={form.runtime} onChange={(runtime) => edit({ runtime })} />
              </Field>
              {!byDevice && (
                <div className="flex flex-col gap-1.5">
                  <span className="font-medium">Persistence</span>
                  <Switch
                    label="Persist flag across authentication steps"
                    hint="Keeps the result before and after somebody signs in. It makes answers slower and does not work with local evaluation."
                    checked={form.persist}
                    onChange={(persist) => edit({ persist })}
                  />
                </div>
              )}
            </Collapsible>
          </div>

          <div className="flex min-w-[min(30rem,100%)] flex-2 flex-col gap-4">
            <section aria-label="Value" className="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4">
              <Cards label="Flag type" options={KINDS} value={form.kind} onChange={(kind) => edit({ kind })} />
              <p className="text-muted">{ABOUT_KIND[form.kind]}</p>
              {form.kind === 'variants' && (
                <div className="flex flex-col gap-3 border-t border-line pt-4">
                  {experiment && (
                    <Banner>
                      Variants are managed by the linked experiment.{' '}
                      <ExperimentLink teamId={teamId} id={experiment.id}>
                        Edit them in the experiment
                      </ExperimentLink>
                    </Banner>
                  )}
                  <fieldset disabled={experiment !== undefined} className="min-w-0 disabled:opacity-70">
                    <VariantsEditor
                      variants={form.variants}
                      problems={problems.variants}
                      sumProblem={problems.variantSum}
                      onChange={(variants) => edit({ variants, conditions: followVariants(form, variants) })}
                    />
                  </fieldset>
                </div>
              )}
              {form.kind === 'config' && (
                <div className="flex flex-col gap-3 border-t border-line pt-4">
                  <p className="text-muted">
                    Remote config flags always return the payload. Get it with <code>{form.encrypted ? 'getRemoteConfigPayload' : 'getFeatureFlagPayload'}</code>.
                    Other calls, such as <code>getFeatureFlag</code>, always return true.
                  </p>
                  <Checkbox
                    label="Encrypt remote configuration payload"
                    hint={
                      isSecret
                        ? 'An encrypted payload has already been saved. Reset it to change this.'
                        : 'It is stored encrypted, shown to nobody after saving, and only servers with a server key can read it.'
                    }
                    checked={form.encrypted}
                    disabled={isSecret}
                    onChange={(encrypted) => edit({ encrypted })}
                  />
                  <JsonField
                    label="Payload"
                    placeholder='Examples: "A string", 2500, {"key": "value"}'
                    readOnly={isSecret}
                    value={form.payload}
                    onChange={(payload) => edit({ payload })}
                    error={problems.payload}
                  />
                  {isSecret && (
                    <div>
                      <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setResetting(true)}>
                        Reset
                      </Button>
                    </div>
                  )}
                </div>
              )}
              {form.kind === 'boolean' && (
                <Collapsible title="Payload" isOpen={hasPayload || problems.payload !== undefined} onToggle={() => setHasPayload(!hasPayload)}>
                  <JsonField
                    label="Payload"
                    hideLabel
                    hint="JSON that comes with the flag when it is true. Everybody can see it in the browser."
                    placeholder='Examples: "A string", 2500, {"key": "value"}'
                    value={form.payload}
                    onChange={(payload) => edit({ payload })}
                    error={problems.payload}
                  />
                </Collapsible>
              )}
            </section>

            {form.kind !== 'config' && (
              <section aria-label="Release conditions" className="flex flex-col gap-3 rounded-lg border border-line bg-surface p-4">
                {experiment && (
                  <Banner>
                    Release conditions are managed by the running experiment.{' '}
                    <ExperimentLink teamId={teamId} id={experiment.id}>
                      Edit them in the experiment
                    </ExperimentLink>
                  </Banner>
                )}
                <div>
                  <h2 className="font-medium">Release conditions</h2>
                  <p className="text-muted">
                    Target users for this flag. A condition matches when all property filters pass and the target falls within the
                    rollout percentage.
                  </p>
                </div>
                {!experiment && (
                  <Checkbox
                    label="Stop evaluation at first matching condition set"
                    hint="The first set that matches decides, also when its rollout leaves somebody out. Otherwise a pass on any set is a pass."
                    checked={form.earlyExit}
                    onChange={(earlyExit) => edit({ earlyExit })}
                  />
                )}
                {form.earlyExit && (
                  <Banner tone="warning">
                    Some server SDKs do not apply this when they evaluate the flag themselves. They look at all condition sets. It
                    always applies when the SDK asks the server.
                  </Banner>
                )}
                {!form.active && (
                  <Banner>
                    This flag is <b>disabled</b>. These release conditions take effect when you enable it.
                  </Banner>
                )}
                {form.enrollment && <Banner>People who joined the early access feature come first: they always get the flag, and who left never does.</Banner>}
                {!experiment && (
                  <Cards<MatchBy>
                    label="Match by"
                    options={[
                      {
                        value: 'properties',
                        label: 'Properties',
                        icon: <Brackets size={16} aria-hidden />,
                        description: 'Target by user or group property filters. Each condition picks its own targeting type.',
                      },
                      {
                        value: 'device',
                        label: 'Device',
                        icon: <Laptop size={16} aria-hidden />,
                        description: 'Stable assignment per device. Good fit for experiments on anonymous users.',
                      },
                    ]}
                    value={byDevice ? 'device' : 'properties'}
                    onChange={(next) => {
                      if ((next === 'device') === byDevice) return
                      if (flag) setBucketing(next)
                      else matchBy(next)
                    }}
                  />
                )}
                <ConditionsEditor
                  teamId={teamId}
                  conditions={form.conditions}
                  onChange={(conditions) => edit({ conditions })}
                  groupType={form.groupType}
                  variants={form.kind === 'variants' ? form.variants.map((variant) => variant.key).filter((name) => name !== '') : []}
                  problems={problems.conditions}
                  readOnly={experiment !== undefined}
                  byDevice={byDevice}
                  noGroups={noGroups}
                />
              </section>
            )}

            <section aria-label="Implementation" className="flex flex-col items-start gap-3 rounded-lg border border-line bg-surface p-4">
              <Button variant="ghost" aria-expanded={showCode} icon={<CodeXml size={14} aria-hidden />} onClick={() => setShowCode(!showCode)}>
                {showCode ? 'Implementation' : 'Show implementation'}
              </Button>
              {showCode && (
                <div className="w-full border-t border-line pt-3">
                  <CodeFor
                    flagKey={key || 'my-flag'}
                    kind={form.kind}
                    variants={form.variants.map((variant) => variant.key)}
                    hasPayload={form.kind === 'variants' ? form.variants.some(({ payload }) => payload.trim() !== '') : form.payload.trim() !== ''}
                    groupType={form.conditions[0]?.aggregation_group_type_index ?? form.groupType}
                    persists={form.persist}
                  />
                </div>
              )}
            </section>
          </div>
        </div>
      </form>
      <ConfirmDialog
        open={asking === 'key'}
        onOpenChange={(open) => !open && setAsking(null)}
        title="Change flag key?"
        confirmLabel="Change key"
        onConfirm={() => (mustAsk ? setAsking('save') : save())}
      >
        Renaming this key will break any existing code that references it, such as <code>getFeatureFlag('{flag?.key}')</code>. Make
        sure to update all SDK calls and integrations.
      </ConfirmDialog>
      <SaveDialog
        open={asking === 'save'}
        flagKey={key}
        changes={changes}
        goesLive={goesLive}
        blocking={blocking}
        teamId={teamId}
        message={defaults.confirm ? defaults.message || DEFAULT_MESSAGE : ''}
        onClose={() => setAsking(null)}
        onSave={save}
      />
      <AskDialog
        open={bucketing !== null}
        onClose={() => setBucketing(null)}
        title="Change bucketing option?"
        size="sm"
        actions={
          <>
            <Button onClick={() => setBucketing(null)}>Cancel</Button>
            <Button
              variant="primary"
              onClick={() => {
                if (bucketing !== null) matchBy(bucketing)
                setBucketing(null)
              }}
            >
              Continue
            </Button>
          </>
        }
      >
        <p>The shares are drawn anew, so people can get another result than before.</p>
      </AskDialog>
      <ConfirmDialog
        open={resetting}
        onOpenChange={setResetting}
        title="Reset payload?"
        confirmLabel="Reset"
        onConfirm={() => {
          edit({ payload: '' })
          setResetting(false)
        }}
      >
        The existing payload stays until the feature flag is saved.
      </ConfirmDialog>
    </>
  )
}

/** Conditions follow a variant that gets another name, and let go of one that is removed. */
function followVariants(form: FlagForm, variants: FlagForm['variants']) {
  const isRename = variants.length === form.variants.length
  const keys = new Set(variants.map(({ key }) => key))
  return form.conditions.map((condition) => {
    if (!condition.variant || keys.has(condition.variant)) return condition
    const index = form.variants.findIndex(({ key }) => key === condition.variant)
    // One that was not in the list before is none of ours.
    if (index === -1) return condition
    return { ...condition, variant: isRename ? (variants[index]?.key ?? null) : null }
  })
}

function TakenKey({ teamId, flag, isSame }: { teamId: number; flag: FeatureFlag; isSame: boolean }) {
  return (
    <span role="status" className={isSame ? 'text-danger' : 'text-warning'}>
      {isSame
        ? `${flag.archived ? 'An archived' : 'A'} feature flag with this key already exists. Choose another key or `
        : `A feature flag with the key “${flag.key}” already exists. Keys that differ only by case are easy to confuse. `}
      <Link className="underline" target="_blank" to="/project/$teamId/feature_flags/$flagId" params={{ teamId, flagId: String(flag.id) }} search={{}}>
        {isSame ? 'open the existing flag' : 'Open it'}
      </Link>
      .
    </span>
  )
}

function ExperimentLink({ teamId, id, children }: { teamId: number; id: number; children: ReactNode }) {
  return (
    <Link className="text-accent underline" to="/project/$teamId/experiments/$experimentId" params={{ teamId, experimentId: String(id) }} search={{ tab: 'variants' }}>
      {children}
    </Link>
  )
}

interface CollapsibleProps {
  title: string
  description?: string
  isOpen: boolean
  onToggle: () => void
  children: ReactNode
}

function Collapsible({ title, description, isOpen, onToggle, children }: CollapsibleProps) {
  return (
    <section aria-label={title} className="rounded-lg border border-line bg-surface">
      <button type="button" aria-expanded={isOpen} onClick={onToggle} className="flex w-full items-center gap-2 px-4 py-3 text-left">
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="font-medium">{title}</span>
          {description !== undefined && <span className="text-xs text-muted">{description}</span>}
        </span>
        {isOpen ? <ChevronDown size={16} aria-hidden className="text-muted" /> : <ChevronRight size={16} aria-hidden className="text-muted" />}
      </button>
      {isOpen && <div className="flex flex-col gap-4 border-t border-line p-4">{children}</div>}
    </section>
  )
}

function Callout({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1 rounded-md bg-warning-soft px-3 py-2">
      <strong className="flex items-center gap-2">
        <TriangleAlert size={16} className="text-warning" aria-hidden />
        {title}
      </strong>
      <p>{children}</p>
    </div>
  )
}

interface SaveDialogProps {
  open: boolean
  teamId: number
  flagKey: string
  changes: string[]
  /** Everybody gets it from now on. */
  goesLive: boolean
  /** Other flags that need this one, which is about to be turned off. */
  blocking: DependentFlag[]
  message: string
  onClose: () => void
  onSave: () => void
}

function SaveDialog({ open, teamId, flagKey, changes, goesLive, blocking, message, onClose, onSave }: SaveDialogProps) {
  return (
    <AskDialog
      open={open}
      onClose={onClose}
      title={`Confirm changes to feature flag “${flagKey}”?`}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={blocking.length > 0} onClick={onSave}>
            {goesLive ? 'Release to all users' : 'Save changes'}
          </Button>
        </>
      }
    >
      <p>You are about to save the following changes:</p>
      <ul className="list-disc pl-5">
        {changes.map((change) => (
          <li key={change}>{change}</li>
        ))}
      </ul>
      {goesLive && (
        <Callout title="This releases the flag to all users">
          After you save, every user who evaluates <strong>{flagKey}</strong> gets it immediately.
        </Callout>
      )}
      {blocking.length > 0 && (
        <Callout title="Cannot disable this feature flag">
          Other feature flags depend on it:{' '}
          {blocking.map(({ id, key }, index) => (
            <span key={id}>
              {index > 0 && ', '}
              <Link className="font-medium underline" target="_blank" to="/project/$teamId/feature_flags/$flagId" params={{ teamId, flagId: String(id) }} search={{}}>
                {key}
              </Link>
            </span>
          ))}
          . Please update or disable these flags first.
        </Callout>
      )}
      {message !== '' && <p>{message}</p>}
    </AskDialog>
  )
}
