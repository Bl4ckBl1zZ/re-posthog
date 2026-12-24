import { useQuery } from '@tanstack/react-query'
import { useRouterState } from '@tanstack/react-router'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'

import { type RecordingSettings, recordingSettingsQuery } from './api'
import { PatternList } from './pattern-list'
import { SavedField } from './saved-field'
import { type Masking, MASKING, maskingOf, toValues, type Values } from './settings'
import { MEMORY } from './tabs'
import { Triggers } from './triggers'
import { type Save, useSave } from './use-settings'

/** What the web SDK records. Every change is saved at once. */
export function SettingsPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  const settings = useQuery(recordingSettingsQuery(team.id))
  // The settings of the project show the same page beside their menu, where nothing leads back to the list.
  const isReplay = useRouterState({ select: ({ location }) => location.pathname.includes('/replay/') })
  return (
    <>
      <SceneHeader
        name={isReplay ? 'Recording settings' : 'Session replay'}
        description="SDKs get these when they start. People who are on your pages now keep the old ones until they load a page again."
        {...(isReplay && {
          back: (
            <BackLink to="/project/$teamId/replay" memoryKey={MEMORY}>
              Session replay
            </BackLink>
          ),
        })}
      />
      {settings.isPending && <LoadingState />}
      {settings.isError && !settings.data && <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />}
      {settings.data && (
        <div className="flex max-w-3xl flex-col gap-5">
          {!isProjectAdmin && <Banner>Only administrators can change these settings.</Banner>}
          <Sections key={team.id} saved={settings.data} disabled={!isProjectAdmin} />
        </div>
      )}
    </>
  )
}

const RETENTION = [
  ['30', '30 days'],
  ['90', '90 days'],
  ['180', '6 months (180 days)'],
  ['365', '1 year (365 days)'],
  ['1825', '5 years (1825 days)'],
] as const

type Asked = { kind: 'headers' | 'bodies' } | { kind: 'retention'; days: string }

function Sections({ saved, disabled }: { saved: RecordingSettings; disabled: boolean }) {
  const save = useSave()
  const values = toValues(saved)
  const [asked, setAsked] = useState<Asked | null>(null)
  const isOff = disabled || !values.enabled
  const off = values.enabled ? undefined : 'Recording is off.'
  return (
    <>
      <Panel title="Session replay" description="Watch what people do on your site or in your app.">
        <Switch label="Record user sessions" checked={values.enabled} onChange={(enabled) => save({ enabled })} disabled={disabled} />
      </Panel>
      <Panel title="Log capture" description="Messages of the browser console, beside the recording.">
        <Switch label="Capture console logs" hint={off} checked={values.console} onChange={(console) => save({ console })} disabled={isOff} />
      </Panel>
      <Panel title="Canvas capture" description="Such as charts, maps and games. What they show is not masked, and makes recordings larger.">
        <Switch label="Capture canvas elements" hint={off} checked={values.canvas} onChange={(canvas) => save({ canvas })} disabled={isOff} />
      </Panel>
      <Triggers values={values} save={save} disabled={disabled} />
      <Privacy values={values} save={save} disabled={disabled} />
      <Panel title="Network capture" description="Addresses, times and results of requests, to find those that are slow or fail.">
        <Switch label="Capture network requests" hint={off} checked={values.requests} onChange={(requests) => save({ requests })} disabled={isOff} />
      </Panel>
      <Panel title="Network headers and payloads" description="What requests send and get, beside their times.">
        <div className="flex flex-col gap-3">
          {!(values.enabled && values.requests) && <p className="text-xs text-muted">Recording and network requests must be on.</p>}
          <Switch
            label="Capture headers"
            hint="They can hold keys."
            checked={values.headers}
            onChange={(headers) => (headers ? setAsked({ kind: 'headers' }) : save({ headers }))}
            disabled={isOff || !values.requests}
          />
          <Switch
            label="Capture bodies"
            hint="They can hold personal data."
            checked={values.bodies}
            onChange={(bodies) => (bodies ? setAsked({ kind: 'bodies' }) : save({ bodies }))}
            disabled={isOff || !values.requests}
          />
        </div>
      </Panel>
      <Panel title="Authorized domains" description="Only these sites are recorded. Without any, all are. An address in the recording conditions does the same, and more.">
        <PatternList
          label="Record only on these sites"
          hint="Such as https://example.com or https://*.example.com."
          isRegex={false}
          placeholder="https://example.com"
          patterns={values.domains}
          onChange={(domains) => save({ domains })}
          disabled={disabled}
        />
      </Panel>
      <Panel title="Data retention" description="How long recordings are kept. Those in collections stay for longer.">
        <Field label="Keep recordings for" hint="Counts for new recordings. Those that are here keep the day on which they end.">
          <Select
            inline
            value={values.retention}
            options={[
              // The server takes any number of days, so one of our own may be set.
              ...(RETENTION.some(([days]) => days === values.retention) ? [] : [{ value: values.retention, label: `${values.retention} days` }]),
              ...RETENTION.map(([value, label]) => ({ value, label })),
            ]}
            onChange={(days) => days !== values.retention && setAsked({ kind: 'retention', days })}
            disabled={disabled}
          />
        </Field>
      </Panel>
      <Ask asked={asked} onClose={() => setAsked(null)} save={save} />
    </>
  )
}

const MASKING_LABELS: Record<Masking, string> = {
  total: 'Total privacy (mask all text and images)',
  normal: 'Normal (mask what people type, but not text and images)',
  passwords: 'Mask only passwords',
}

function Privacy({ values, save, disabled }: { values: Values; save: Save; disabled: boolean }) {
  const level = maskingOf(values)
  return (
    <Panel title="Privacy and masking" description="Masked text never leaves the browser or the phone.">
      <div className="flex flex-col gap-4">
        <h3 className="font-semibold">Web</h3>
        <Field label="Masking">
          <Select<Masking | 'own'>
            value={level ?? 'own'}
            options={[
              ...(Object.keys(MASKING) as Masking[]).map((value) => ({ value, label: MASKING_LABELS[value] })),
              ...(level === null ? [{ value: 'own' as const, label: 'Your own mixture' }] : []),
            ]}
            onChange={(next) => next !== 'own' && next !== level && save({ ...MASKING[next] })}
            disabled={disabled}
          />
        </Field>
        <SavedField
          label="Also mask the text of these elements"
          hint="A CSS selector, such as .private. * is all text."
          mono
          value={values.maskText}
          problem={badSelector}
          onSave={(maskText) => save({ maskText })}
          disabled={disabled}
        />
        <h3 className="font-semibold">Mobile apps</h3>
        <Switch label="Always mask all text in mobile apps" checked={values.mobileText} onChange={(mobileText) => save({ mobileText })} disabled={disabled} />
        <Switch label="Always mask all images in mobile apps" checked={values.mobileImages} onChange={(mobileImages) => save({ mobileImages })} disabled={disabled} />
        <p className="text-xs text-muted">Mobile SDKs mask all text and images by themselves. These keep it so, even if your app switches it off in its code.</p>
      </div>
    </Panel>
  )
}

/** The SDK throws on one that the browser cannot read, and then records nothing. */
export function badSelector(selector: string): string | undefined {
  if (selector.trim() === '') return undefined
  try {
    document.createElement('div').querySelector(selector)
    return undefined
  } catch {
    return 'This is not a CSS selector'
  }
}

/** Before something that can store personal data, or that cannot be taken back for what comes in meanwhile. */
function Ask({ asked, onClose, save }: { asked: Asked | null; onClose: () => void; save: Save }) {
  const act = (label: string, change: Partial<Values>, text: ReactNode) => (
    <div className="flex flex-col gap-3">
      <div>{text}</div>
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button
          variant="primary"
          onClick={() => {
            save(change)
            onClose()
          }}
        >
          {label}
        </Button>
      </DialogActions>
    </div>
  )
  const warning = (
    <p>
      The SDK takes out some of what is known to be secret, such as authorization headers, but it cannot know all of it. If there can be more, give the SDK a function that masks it when you start it.
    </p>
  )
  const title = asked?.kind === 'headers' ? 'Capture headers?' : asked?.kind === 'bodies' ? 'Capture bodies?' : 'Change how long recordings are kept?'
  return (
    <Dialog open={asked !== null} onOpenChange={(open) => !open && onClose()} title={title}>
      {asked?.kind === 'headers' && act('Capture headers', { headers: true }, warning)}
      {asked?.kind === 'bodies' && act('Capture bodies', { bodies: true }, warning)}
      {asked?.kind === 'retention' &&
        act(`Keep them for ${asked.days} days`, { retention: asked.days }, 'This only counts for recordings that start from now on. Those that are here keep the day on which they end.')}
    </Dialog>
  )
}
