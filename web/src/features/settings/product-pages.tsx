import { Link } from '@tanstack/react-router'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton, LinkButton } from '@/components/button'
import { TextField } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'

import type { EnvironmentSettings } from './api'
import { ChannelTypes } from './channel-types'
import { AddRow, EnvironmentSettingsPage, SettingForm, SettingSwitch } from './environment-page'
import { useEnvironmentSave } from './save'
import { Setting } from './setting'

export function ErrorTrackingPage() {
  const { team } = useCurrentProject()
  return (
    <EnvironmentSettingsPage title="Error tracking">
      {({ settings }) => (
        <>
          <Setting
            id="error-tracking-exception-autocapture"
            description="The web SDK records errors that your code does not catch, also in promises. Each is an event."
          >
            <SettingSwitch
              label="Enable exception autocapture"
              checked={settings.autocapture_exceptions_opt_in === true}
              toChange={(on) => ({ settings: { autocapture_exceptions_opt_in: on } })}
            />
          </Setting>
          <Setting
            id="error-tracking-configuration"
            description="Which errors belong together, who gets them, which are left out, and the files that make their traces readable."
          >
            <div className="flex flex-wrap gap-2">
              <LinkButton to="/project/$teamId/error_tracking/rules" params={{ teamId: team.id }}>
                Rules
              </LinkButton>
              <LinkButton to="/project/$teamId/error_tracking/source-maps" params={{ teamId: team.id }}>
                Source maps
              </LinkButton>
            </div>
          </Setting>
        </>
      )}
    </EnvironmentSettingsPage>
  )
}

const METHODS = [
  { value: 'bayesian', label: 'Bayesian', hint: 'Says how likely it is that a variant is better.' },
  { value: 'frequentist', label: 'Frequentist', hint: 'Says how likely such a difference is by chance, with p-values.' },
] as const

const LEVELS = ['0.9', '0.95', '0.99'] as const

export function ExperimentsPage() {
  const { save, disabled } = useEnvironmentSave()
  return (
    <EnvironmentSettingsPage title="Experiments">
      {({ settings }) => {
        const level = Number(settings.default_experiment_confidence_level ?? 0.95)
        return (
          <>
            <Setting
              id="environment-experiment-stats-method"
              description="The method that new experiments start with. Each experiment can have another one."
            >
              <fieldset disabled={disabled} className="max-w-lg">
                <RadioGroup
                  label="Statistical method"
                  name="default_experiment_stats_method"
                  options={METHODS}
                  value={settings.default_experiment_stats_method === 'frequentist' ? 'frequentist' : 'bayesian'}
                  onChange={(next) => !disabled && save.mutate({ settings: { default_experiment_stats_method: next } })}
                />
              </fieldset>
            </Setting>
            <Setting
              id="environment-experiment-confidence-level"
              description="A higher level makes fewer mistakes and needs more data. Each experiment can have another one."
            >
              <SettingForm
                saved={{ level: String(Math.round(level * 1000) / 10) }}
                toChange={({ level: next }) => ({ settings: { default_experiment_confidence_level: Number(next) / 100 } })}
              >
                {(values, edit, isOff) => (
                  <>
                    <TextField
                      label="Confidence level, in percent"
                      name="settings"
                      type="number"
                      min={50}
                      max={99.9}
                      step="any"
                      required
                      value={values.level}
                      onValueChange={(next) => edit({ level: next })}
                      disabled={isOff}
                    />
                    {!isOff && (
                      <div className="flex gap-2">
                        {LEVELS.map((usual) => (
                          <Button key={usual} size="sm" onClick={() => edit({ level: String(Number(usual) * 100) })}>
                            {Number(usual) * 100}%
                          </Button>
                        ))}
                      </div>
                    )}
                  </>
                )}
              </SettingForm>
            </Setting>
            <Setting
              id="environment-experiment-matured-users"
              description="New experiments count people only when their whole conversion window is over. Each experiment can do it in another way."
            >
              <SettingSwitch
                label="Only count users whose conversion window is over"
                checked={settings.default_only_count_matured_users === true}
                toChange={(on) => ({ settings: { default_only_count_matured_users: on } })}
              />
            </Setting>
          </>
        )
      }}
    </EnvironmentSettingsPage>
  )
}

export function FeatureFlagsPage() {
  return (
    <EnvironmentSettingsPage title="Feature flags">
      {({ settings }) => (
        <Setting
          id="feature-flags-interface"
          description="People keep the variant that they saw before they signed in. This is slower, and not every SDK can do it."
        >
          <SettingSwitch
            label="Enable flag persistence by default"
            hint="For new feature flags. Those that exist stay as they are."
            checked={settings.flags_persistence_default === true}
            toChange={(on) => ({ settings: { flags_persistence_default: on } })}
          />
        </Setting>
      )}
    </EnvironmentSettingsPage>
  )
}

export function SurveysPage() {
  return (
    <EnvironmentSettingsPage title="Surveys">
      {({ settings }) => (
        <Setting
          id="surveys-interface"
          description="Without this the web SDK shows no survey by itself. Surveys on a page of their own and those that your code shows go on."
        >
          <SettingSwitch
            label="Enable surveys"
            checked={settings.surveys_opt_in === true}
            toChange={(on) => ({ settings: { surveys_opt_in: on } })}
          />
        </Setting>
      )}
    </EnvironmentSettingsPage>
  )
}

export function WebAnalyticsPage() {
  return (
    <EnvironmentSettingsPage title="Web analytics">
      {(environment, disabled) => (
        <>
          <Setting id="web-analytics-authorized-urls" description="The web addresses of your app. A * stands for any text.">
            <AddressList saved={environment.app_urls} disabled={disabled} />
          </Setting>
          <Setting
            id="channel-type"
            description="Rules that put visits into channels. The first one that fits counts. Without one, the usual channels are used."
          >
            <ChannelTypes modifiers={environment.settings.modifiers} disabled={disabled} />
          </Setting>
          <Setting
            id="cookieless-server-hash-mode"
            description="Counts visitors with a hash of address, browser and site that nobody can turn back, and without cookies. Turn it on here, and then use cookieless_mode in posthog-js."
          >
            <SettingSwitch
              label="Count visitors without cookies"
              hint="A visitor is recognised for a day. The address is not stored, so these events have no country. While this is off, they are dropped."
              checked={environment.cookieless_enabled}
              toChange={(cookieless_enabled) => ({ cookieless_enabled })}
            />
          </Setting>
          <Setting id="web-vitals-autocapture" description="How fast pages show up and react for your visitors, for the page of web vitals.">
            <WebVitals environment={environment} />
          </Setting>
        </>
      )}
    </EnvironmentSettingsPage>
  )
}

const checkAddress = (text: string) => (/^https?:\/\/[^\s/]+/.test(text) ? undefined : 'An address begins with https:// or http://')

/** Web addresses, each changed on its own and saved at once. */
export function AddressList({ saved, disabled }: { saved: string[]; disabled: boolean }) {
  const { save } = useEnvironmentSave()
  const [editing, setEditing] = useState<number | 'new' | null>(null)
  const send = (app_urls: string[]) => {
    save.mutate({ app_urls: [...new Set(app_urls)] })
    setEditing(null)
  }
  const row = (start: string, onAdd: (text: string) => void) => (
    <AddRow
      label="Web address"
      placeholder="https://app.example.com"
      addLabel="Save"
      start={start}
      problem={checkAddress}
      onAdd={onAdd}
      onCancel={() => setEditing(null)}
    />
  )
  return (
    <div className="flex max-w-3xl flex-col gap-2">
      {!disabled && editing !== 'new' && (
        <div>
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
            Add authorized URL
          </Button>
        </div>
      )}
      {editing === 'new' && row('https://', (text) => send([...saved, text]))}
      {saved.length === 0 && editing !== 'new' && (
        <p className="rounded-md border border-dashed border-line p-4 text-muted">There are no authorized URLs yet.</p>
      )}
      <ul aria-label="Web addresses of your app" className="flex flex-col gap-2">
        {saved.map((url, index) =>
          editing === index ? (
            <li key={url}>{row(url, (text) => send(saved.with(index, text)))}</li>
          ) : (
            <li key={url} className="flex min-h-11 items-center gap-2 rounded-md border border-line bg-surface px-3 py-1.5">
              <span className="min-w-0 flex-1 wrap-anywhere">{url}</span>
              {!disabled && (
                <>
                  <IconButton size="sm" label={`Edit ${url}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(index)} />
                  <IconButton size="sm" label={`Remove ${url}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => send(saved.toSpliced(index, 1))} />
                </>
              )}
            </li>
          ),
        )}
      </ul>
    </div>
  )
}

const METRICS = ['CLS', 'FCP', 'INP', 'LCP'] as const

/** The switch, and one for each number that is measured. */
export function WebVitals({ environment: { settings } }: { environment: EnvironmentSettings }) {
  const isOn = settings.autocapture_web_vitals_opt_in === true
  const saved = settings.autocapture_web_vitals_allowed_metrics
  // Without a list all of them are measured.
  const chosen: readonly string[] = Array.isArray(saved) ? saved.map(String) : METRICS
  return (
    <div className="flex flex-col gap-2">
      <SettingSwitch
        label="Enable web vitals autocapture"
        checked={isOn}
        toChange={(on) => ({ settings: { autocapture_web_vitals_opt_in: on } })}
      />
      <div className="flex flex-wrap gap-2">
        {METRICS.map((metric) => (
          <SettingSwitch
            key={metric}
            label={`Capture ${metric}`}
            checked={chosen.includes(metric)}
            disabled={!isOn}
            toChange={(on) => ({
              settings: { autocapture_web_vitals_allowed_metrics: METRICS.filter((one) => (one === metric ? on : chosen.includes(one))) },
            })}
          />
        ))}
      </div>
    </div>
  )
}

export function AutocapturePage() {
  const { team } = useCurrentProject()
  return (
    <EnvironmentSettingsPage title="Autocapture">
      {(environment) => (
        <>
          <Setting
            id="autocapture"
            description="The web SDK records what people click, change and send, without code for each button. In React Native and iOS you turn it on in the code."
          >
            <SettingSwitch
              label="Enable autocapture for web"
              checked={environment.settings.autocapture_opt_out !== true}
              toChange={(on) => ({ settings: { autocapture_opt_out: !on } })}
            />
          </Setting>
          <Setting id="web-vitals" description="Measures in Chrome and Edge how fast pages show up and react (LCP, CLS, FCP and INP), for web analytics and session replay.">
            <WebVitals environment={environment} />
          </Setting>
          <Setting
            id="dead-clicks-autocapture"
            description="Records clicks after which nothing happens: the page does not scroll, change or select text. They show what people take for a button."
          >
            <SettingSwitch
              label="Enable dead clicks autocapture"
              checked={environment.settings.capture_dead_clicks === true}
              toChange={(on) => ({ settings: { capture_dead_clicks: on } })}
            />
          </Setting>
          <p className="text-muted">
            Errors have their switch at{' '}
            <Link to="/project/$teamId/settings/error-tracking" params={{ teamId: team.id }} className="font-medium text-accent hover:underline">
              Error tracking
            </Link>
            , and requests in recordings at{' '}
            <Link to="/project/$teamId/settings/recordings" params={{ teamId: team.id }} className="font-medium text-accent hover:underline">
              Session replay
            </Link>
            .
          </p>
        </>
      )}
    </EnvironmentSettingsPage>
  )
}

export function PrivacyPage() {
  return (
    <EnvironmentSettingsPage title="Privacy">
      {(environment) => (
        <>
          <Setting
            id="datacapture"
            description="The address of a visitor is used to find the country and the city, and then thrown away. Addresses that are stored already stay."
          >
            <SettingSwitch
              label="Discard client IP data"
              checked={environment.anonymize_ips}
              toChange={(anonymize_ips) => ({ anonymize_ips })}
            />
          </Setting>
          <Setting
            id="person-processing"
            description="New events can be stored without a person and without properties of one. Persons that exist stay."
          >
            <SettingSwitch
              label="Do not store persons"
              checked={environment.person_processing_opt_out}
              toChange={(person_processing_opt_out) => ({ person_processing_opt_out })}
            />
          </Setting>
        </>
      )}
    </EnvironmentSettingsPage>
  )
}
