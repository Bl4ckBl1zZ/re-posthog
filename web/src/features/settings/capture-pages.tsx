import { Field, TextArea, TextField } from '@/components/field'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'

import { EnvironmentForm, EnvironmentPage, fromLines, toLines } from './environment-form'

/** Each is a setting with PostHog's name. `opt_out` means that it is on without the setting. */
const AUTOCAPTURE = [
  {
    name: 'autocapture_opt_out',
    label: 'Clicks and form changes',
    hint: 'Records what people click, change and submit, without code for each button.',
  },
  { name: 'heatmaps_opt_in', label: 'Heatmaps', hint: 'Records where people click, move and scroll.' },
  { name: 'capture_dead_clicks', label: 'Dead clicks', hint: 'Records clicks after which nothing happens.' },
  {
    name: 'autocapture_web_vitals_opt_in',
    label: 'Web vitals',
    hint: 'Measures how fast pages show up and react for real visitors.',
  },
  { name: 'capture_performance_opt_in', label: 'Network timing', hint: 'Adds the time of requests to recordings.' },
  { name: 'autocapture_exceptions_opt_in', label: 'Errors', hint: 'Records errors that your code does not catch.' },
] as const

const isOptOut = (name: string) => name.endsWith('_opt_out')

export function AutocapturePage() {
  return (
    <EnvironmentPage title="Autocapture" description="What the web SDK records by itself. It asks for this when a page loads.">
      {({ settings }, disabled) => (
        <EnvironmentForm
          title="Record"
          disabled={disabled}
          saved={
            Object.fromEntries(
              AUTOCAPTURE.map(({ name }) => [name, Boolean(settings[name]) !== isOptOut(name)]),
            )
          }
          toChange={(changed) => ({
            settings: Object.fromEntries(Object.entries(changed).map(([name, on]) => [name, on !== isOptOut(name)])),
          })}
        >
          {(values, edit) =>
            AUTOCAPTURE.map(({ name, label, hint }) => (
              <Switch
                key={name}
                label={label}
                hint={hint}
                checked={values[name] ?? false}
                onChange={(on) => edit({ [name]: on })}
                disabled={disabled}
              />
            ))
          }
        </EnvironmentForm>
      )}
    </EnvironmentPage>
  )
}

const MASKING = {
  text: { maskAllInputs: true, maskTextSelector: '*' },
  inputs: { maskAllInputs: true, maskTextSelector: null },
  passwords: { maskAllInputs: false, maskTextSelector: null },
}
type Masking = keyof typeof MASKING
type MaskingConfig = Partial<(typeof MASKING)[Masking]>

function maskingOf(config: MaskingConfig | null | undefined): Masking {
  if (config?.maskTextSelector === '*') return 'text'
  return config?.maskAllInputs === false ? 'passwords' : 'inputs'
}

const DURATIONS = [0, 1, 2, 5, 10, 15]

export function RecordingsPage() {
  return (
    <EnvironmentPage title="Recordings" description="Which visits are recorded, and what is hidden in them.">
      {({ settings, session_recording_opt_in }, disabled) => {
        const domains = settings.recording_domains as string[] | null | undefined
        const masking = settings.session_recording_masking_config as MaskingConfig | null | undefined
        const replay = settings.session_replay_config as { record_canvas?: boolean } | null | undefined
        const rate = settings.session_recording_sample_rate as string | number | null | undefined
        const least = Number(settings.session_recording_minimum_duration_milliseconds ?? 0) / 1000
        return (
          <EnvironmentForm
            title="Recording"
            disabled={disabled}
            saved={{
              on: session_recording_opt_in,
              percent: String(Math.round(Number(rate ?? 1) * 10_000) / 100),
              least,
              masking: maskingOf(masking),
              console: Boolean(settings.capture_console_log_opt_in),
              canvas: replay?.record_canvas === true,
              domains: toLines(domains ?? []),
            }}
            toChange={(changed) => {
              const next: Record<string, unknown> = {}
              if (changed.percent !== undefined) {
                next.session_recording_sample_rate = Number(changed.percent) >= 100 ? null : String(Number(changed.percent) / 100)
              }
              if (changed.least !== undefined) {
                next.session_recording_minimum_duration_milliseconds = changed.least === 0 ? null : changed.least * 1000
              }
              if (changed.masking !== undefined) {
                next.session_recording_masking_config = { ...masking, ...MASKING[changed.masking] }
              }
              if (changed.console !== undefined) next.capture_console_log_opt_in = changed.console
              if (changed.canvas !== undefined) next.session_replay_config = { ...replay, record_canvas: changed.canvas }
              if (changed.domains !== undefined) next.recording_domains = fromLines(changed.domains)
              return {
                ...(changed.on !== undefined && { session_recording_opt_in: changed.on }),
                ...(Object.keys(next).length > 0 && { settings: next }),
              }
            }}
          >
            {(values, edit) => (
              <>
                <Switch
                  label="Record visits"
                  hint="The web and mobile SDKs start recording when this is on."
                  checked={values.on}
                  onChange={(on) => edit({ on })}
                  disabled={disabled}
                />
                <TextField
                  label="Share of visits, in percent"
                  name="settings"
                  type="number"
                  min={0}
                  max={100}
                  step="any"
                  required
                  value={values.percent}
                  onValueChange={(percent) => edit({ percent })}
                  disabled={disabled}
                />
                <Field label="Leave out visits shorter than">
                  <Select
                    options={[...new Set([...DURATIONS, least])]
                      .sort((a, b) => a - b)
                      .map((seconds) => ({
                        value: String(seconds),
                        label: seconds === 0 ? 'Keep all' : `${seconds} s`,
                      }))}
                    value={String(values.least)}
                    onChange={(seconds) => edit({ least: Number(seconds) })}
                    disabled={disabled}
                  />
                </Field>
                <Field label="Hide" hint="What is hidden never leaves the browser. Applies to new recordings.">
                  <Select
                    options={[
                      { value: 'text', label: 'All text' },
                      { value: 'inputs', label: 'What people type' },
                      { value: 'passwords', label: 'Only passwords' },
                    ]}
                    value={values.masking}
                    onChange={(next) => edit({ masking: next })}
                    disabled={disabled}
                  />
                </Field>
                <Switch
                  label="Console messages"
                  hint="They can hold personal data."
                  checked={values.console}
                  onChange={(on) => edit({ console: on })}
                  disabled={disabled}
                />
                <Switch
                  label="Canvas elements"
                  hint="Drawings and games. They are recorded as pictures, and nothing in them is hidden."
                  checked={values.canvas}
                  onChange={(canvas) => edit({ canvas })}
                  disabled={disabled}
                />
                <Field
                  label="Only on these web addresses"
                  hint="One per line, such as https://*.example.com. Empty means everywhere."
                >
                  <TextArea
                    mono
                    rows={3}
                    value={values.domains}
                    onChange={({ target }) => edit({ domains: target.value })}
                    disabled={disabled}
                  />
                </Field>
              </>
            )}
          </EnvironmentForm>
        )
      }}
    </EnvironmentPage>
  )
}
