import type { ProjectPath } from '@/app/nav'

/** What a kind of warning means, and what someone can do about it. */
export interface Explanation {
  title: string
  /** Whether events are missing because of it. */
  effect: 'dropped' | 'changed' | 'merge'
  about: string
  advice: string
  /** Where it can be done. */
  page?: ProjectPath
}

export const EFFECTS = {
  dropped: { label: 'Events dropped', tone: 'danger' },
  changed: { label: 'Events changed', tone: 'warning' },
  merge: { label: 'Persons not merged', tone: 'warning' },
} as const

const cookieless = (missing: string): Explanation => ({
  title: `Cookieless event without ${missing}`,
  effect: 'dropped',
  about: `Without cookies, a visitor is told from others by their address, browser and site. This event had no ${missing}.`,
  advice: 'If events go through a proxy or a server of yours, let it pass on the original headers and address.',
})

/** Names are those that the server and PostHog use. */
const EXPLANATIONS: Record<string, Explanation> = {
  client_clock_wrong: {
    title: 'Clock of the device is wrong',
    effect: 'changed',
    about: 'The device sent its events with a time that is over an hour off. The times of its events were corrected.',
    advice: 'Nothing, if it is a few devices. If it is most of them, look at the time zone or clock of the server that sends them.',
  },
  cannot_merge_already_identified: {
    title: 'Merge refused: person is identified already',
    effect: 'merge',
    about: 'identify() or alias() asked to join two persons who both have an account. That would mix up two people.',
    advice: 'Call reset() when someone signs out, so that the next person on the device starts fresh. The events are stored.',
  },
  cannot_merge_with_illegal_distinct_id: {
    title: 'Merge refused: this is no real ID',
    effect: 'merge',
    about: 'identify() was called with a value such as "null", "undefined", "0" or "anonymous", which many people would share.',
    advice: 'Call identify() only once the ID of the user is known.',
  },
  person_properties_size_violation: {
    title: 'Properties of a person are too large',
    effect: 'changed',
    about: 'The properties of one person would be larger than allowed. The event is stored, its changes to the person are not all.',
    advice: 'Do not store lists that keep growing, or whole documents, with $set. Send them as properties of events.',
  },
  invalid_process_person_profile: {
    title: '$process_person_profile is neither true nor false',
    effect: 'changed',
    about: 'The property was ignored, so the event was handled with a person as usual.',
    advice: 'Send true or false, not text or a number.',
  },
  invalid_event_when_process_person_profile_is_false: {
    title: 'Event that needs a person, sent without one',
    effect: 'dropped',
    about: '$identify, $create_alias, $merge_dangerously and $groupidentify do nothing without a person, but came with $process_person_profile set to false.',
    advice: 'Leave out $process_person_profile for these events.',
  },
  event_dropped_person_processing_disabled: {
    title: 'Event that needs a person, but persons are off',
    effect: 'dropped',
    about: 'The project is set to store no persons, and this event is only about a person.',
    advice: 'Remove identify() and alias() from the app, or turn persons on in the settings of the project.',
  },
  event_filter: {
    title: 'Dropped by the filter of the project',
    effect: 'dropped',
    about: 'The rules of the project say that such events are not stored.',
    advice: 'Nothing, if that is what you want. Otherwise change the rules.',
    page: '/project/$teamId/data-management/event-filtering',
  },
  event_dropped_too_old: {
    title: 'Event is too old',
    effect: 'dropped',
    about: 'The project drops events that are older than its limit.',
    advice: 'Raise the limit in the settings of the project if you need events from devices that were offline for long.',
    page: '/project/$teamId/settings/project',
  },
  skipping_event_invalid_distinct_id: {
    title: 'Distinct ID is too long',
    effect: 'dropped',
    about: 'A distinct ID may have at most 400 characters.',
    advice: 'Use a short, fixed ID, such as the one in your database.',
  },
  invalid_group_set: {
    title: 'Properties of a group are not an object',
    effect: 'dropped',
    about: '$group_set of a $groupidentify event must be an object with names and values.',
    advice: 'Send for example { "$group_set": { "name": "Acme" } }.',
  },
  group_key_too_long: {
    title: 'Key of a group is too long',
    effect: 'dropped',
    about: 'The key of a group may have at most 400 characters.',
    advice: 'Use a short, fixed key, such as the ID of the company.',
  },
  group_type_too_long: {
    title: 'Type of a group is too long',
    effect: 'dropped',
    about: 'The type of a group may have at most 400 characters.',
    advice: 'Use a word such as "company". The type is the first value of group(), the key the second.',
  },
  heatmap_not_stored: {
    title: 'Heatmap data is not stored',
    effect: 'dropped',
    about: 'This server has no heatmaps. Other events are not affected.',
    advice: 'Turn heatmaps off in the options of the SDK to save traffic.',
  },
  event_too_big: {
    title: 'Event is too large',
    effect: 'dropped',
    about: 'An event may have 1 MB, and one of AI observability 12 MB. The sample has its name.',
    advice: 'Send less in its properties. For AI calls, leave files and long documents out of the prompt that you record.',
  },
  ai_event_refused: {
    title: 'AI event refused',
    effect: 'dropped',
    about: 'A call to a model was sent in a form that cannot be stored. The sample has the reason.',
    advice: 'Update the SDK. If you send the events yourself, compare them with the reason in the sample.',
  },
  client_ingestion_warning: {
    title: 'Warning of the SDK',
    effect: 'changed',
    about: 'The SDK in your app has noticed a problem and reported it.',
    advice: 'Open the console of the browser in your app: the SDK writes there what is wrong.',
  },
  cookieless_team_disabled: {
    title: 'Cookieless tracking is off',
    effect: 'dropped',
    about: 'The SDK works without cookies, but the project does not allow it.',
    advice: 'Turn on “Cookieless tracking” in the settings of web analytics, or remove cookieless_mode from the settings of the SDK.',
    page: '/project/$teamId/settings/web-analytics',
  },
  cookieless_missing_user_agent: cookieless('browser'),
  cookieless_missing_ip: cookieless('address'),
  cookieless_missing_host: cookieless('site'),
  cookieless_timestamp_out_of_range: {
    title: 'Cookieless event is too old',
    effect: 'dropped',
    about: 'The keys that tell visitors apart are deleted after a few days, for their privacy.',
    advice: 'Nothing. This happens to devices that were offline for long.',
  },
  cookieless_unsupported_event: {
    title: 'Event that cookieless tracking cannot use',
    effect: 'dropped',
    about: '$create_alias and $merge_dangerously need a person who can be recognised, and here there is none.',
    advice: 'Do not call alias() where the SDK works without cookies.',
  },
}

/** A newer server can have kinds that this app does not know. */
export function explain(type: string): Explanation {
  return Object.hasOwn(EXPLANATIONS, type) && EXPLANATIONS[type]
    ? EXPLANATIONS[type]
    : { title: type.replaceAll('_', ' '), effect: 'changed', about: 'There is no description of this warning.', advice: 'Look at the example, and compare it with what your app sends.' }
}

export interface IngestionWarning {
  type: string
  count: number
  last_seen_at: string
  /** One number for each day, the oldest first. */
  per_day: number[]
  sample: Record<string, unknown>
}
