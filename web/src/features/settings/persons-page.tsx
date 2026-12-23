import { Field, TextArea } from '@/components/field'
import { Switch } from '@/components/switch'

import { EnvironmentForm, EnvironmentPage, fromLines, toLines } from './environment-form'

const NAMES = 'person_display_name_properties'

const namesIn = (value: unknown) =>
  Array.isArray(value) ? value.filter((name): name is string => typeof name === 'string') : []

export function PersonsPage() {
  return (
    <EnvironmentPage title="Person settings" description="What is stored about the people who use your app, and how they are shown.">
      {(settings, disabled) => (
        <EnvironmentForm
          title="Persons"
          disabled={disabled}
          saved={{
            names: toLines(namesIn(settings.settings[NAMES])),
            person_properties_current: settings.person_properties_current,
            person_processing_opt_out: settings.person_processing_opt_out,
          }}
          toChange={({ names, ...rest }) => {
            const list = fromLines(names ?? '')
            return { ...rest, ...(names !== undefined && { settings: { [NAMES]: list.length > 0 ? list : null } }) }
          }}
        >
          {(values, edit) => (
            <>
              <Field
                label="Properties for the name"
                name="settings"
                hint="One per line. A person is shown by the first one that they have, or else by a distinct ID. Empty: email, name and username."
              >
                <TextArea
                  mono
                  rows={3}
                  value={values.names}
                  placeholder={'email\nname\nusername'}
                  onChange={({ target }) => edit({ names: target.value })}
                  disabled={disabled}
                />
              </Field>
              <Switch
                label="Use the current properties of persons"
                hint="On: a filter such as plan = pro finds all events of people who are on it now. Off: it finds the events that they sent while they were. Changes the numbers of existing charts."
                checked={values.person_properties_current}
                onChange={(person_properties_current) => edit({ person_properties_current })}
                disabled={disabled}
              />
              <Switch
                label="Do not store persons"
                hint="New events are stored without a person and without properties of one. Persons that exist stay."
                checked={values.person_processing_opt_out}
                onChange={(person_processing_opt_out) => edit({ person_processing_opt_out })}
                disabled={disabled}
              />
            </>
          )}
        </EnvironmentForm>
      )}
    </EnvironmentPage>
  )
}
