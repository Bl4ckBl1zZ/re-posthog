import { Switch } from '@/components/switch'

import { EnvironmentForm, EnvironmentPage } from './environment-form'

/** Each is a setting with PostHog's name. `opt_out` means that it is on without the setting. */
const AUTOCAPTURE = [
  {
    name: 'autocapture_opt_out',
    label: 'Clicks and form changes',
    hint: 'Records what people click, change and submit, without code for each button.',
  },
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
