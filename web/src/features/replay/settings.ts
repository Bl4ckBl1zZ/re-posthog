import type { MaskingConfig, RecordingOptions, RecordingSettings, UrlRule } from './api'

const toUrls = (rules: UrlRule[] | null | undefined) => (rules ?? []).map(({ url }) => url)
export const toRules = (urls: readonly string[]): UrlRule[] => urls.map((url) => ({ url, matching: 'regex' }))

/** A browser could not read it, and would then record nothing, or everything. */
export function isBadPattern(pattern: string): boolean {
  try {
    new RegExp(pattern)
    return false
  } catch {
    return true
  }
}

/** Whether one of the patterns is in the address, as the SDK looks for it. */
export const fitsAny = (patterns: readonly string[], url: string) =>
  patterns.some((pattern) => !isBadPattern(pattern) && new RegExp(pattern).test(url))

/** The usual ways to hide things, by PostHog's names for them. */
export const MASKING = {
  total: { maskInputs: true, maskText: '*', blocked: 'img' },
  normal: { maskInputs: true, maskText: '', blocked: '' },
  passwords: { maskInputs: false, maskText: '', blocked: '' },
} as const
export type Masking = keyof typeof MASKING

/** Null for a mixture of our own, such as with a selector. */
export const maskingOf = ({ maskInputs, maskText, blocked }: Pick<Values, 'maskInputs' | 'maskText' | 'blocked'>): Masking | null =>
  (Object.keys(MASKING) as Masking[]).find((name) => {
    const usual = MASKING[name]
    return usual.maskInputs === maskInputs && usual.maskText === maskText && usual.blocked === blocked
  }) ?? null

/** One trigger is enough and every session is one, so the triggers do nothing. */
export const recordsAll = ({ match, sample, triggerUrls, events, flag }: Values) =>
  match === 'any' && Number(sample) === 100 && (triggerUrls.length > 0 || events.length > 0 || flag !== null)

/** The settings as they are typed. */
export function toValues({ session_recording_opt_in, replay_retention_days, settings }: Partial<RecordingSettings>) {
  const {
    capture_console_log_opt_in: console,
    capture_performance_opt_in: requests,
    session_recording_sample_rate: rate,
    session_recording_minimum_duration_milliseconds: minimum,
    session_recording_network_payload_capture_config: network,
    session_recording_masking_config: masking,
    session_replay_config: replay,
    recording_domains: domains,
    session_recording_url_trigger_config: triggerUrls,
    session_recording_url_blocklist_config: blockedUrls,
    session_recording_event_trigger_config: events,
    session_recording_trigger_match_type_config: match,
    session_recording_linked_flag: flag,
    session_recording_trigger_groups: groups,
  } = settings ?? {}
  return {
    enabled: session_recording_opt_in ?? false,
    retention: String(replay_retention_days ?? 30),
    sample: String(Math.round(Number(rate ?? 1) * 10_000) / 100),
    minimum: String((minimum ?? 0) / 1000),
    console: console ?? false,
    requests: requests ?? false,
    canvas: replay?.record_canvas ?? false,
    headers: network?.recordHeaders ?? false,
    bodies: network?.recordBody ?? false,
    maskInputs: masking?.maskAllInputs ?? true,
    maskText: masking?.maskTextSelector ?? '',
    blocked: masking?.blockSelector ?? '',
    mobileText: masking?.mobile?.maskAllText ?? false,
    mobileImages: masking?.mobile?.maskAllImages ?? false,
    domains: domains ?? [],
    triggerUrls: toUrls(triggerUrls),
    blockedUrls: toUrls(blockedUrls),
    events: events ?? [],
    match: match ?? 'all',
    flag: flag ?? null,
    groups: groups?.groups ?? null,
  }
}

export type Values = ReturnType<typeof toValues>

const MASKING_KEYS = ['maskInputs', 'maskText', 'blocked', 'mobileText', 'mobileImages'] as const

function toMasking({ maskInputs, maskText, blocked, mobileText, mobileImages }: Partial<Values>, saved: MaskingConfig): MaskingConfig {
  const { maskTextSelector, blockSelector, mobile, ...rest } = saved
  // An empty selector is an error in browsers, so it must not be there at all.
  const text = (maskText ?? maskTextSelector ?? '').trim()
  const block = (blocked ?? blockSelector ?? '').trim()
  const phones = {
    ...mobile,
    ...(mobileText !== undefined && { maskAllText: mobileText }),
    ...(mobileImages !== undefined && { maskAllImages: mobileImages }),
  }
  return {
    ...rest,
    ...(maskInputs !== undefined && { maskAllInputs: maskInputs }),
    ...(text !== '' && { maskTextSelector: text }),
    ...(block !== '' && { blockSelector: block }),
    ...(Object.keys(phones).length > 0 && { mobile: phones }),
  }
}

/** Only what was changed. The objects in it are replaced as a whole, so what else is in them goes along. */
export function toBody(changed: Partial<Values>, saved: Partial<RecordingSettings>): Partial<RecordingSettings> {
  const settings: RecordingOptions = {}
  const { sample, minimum, console, requests, canvas, headers, bodies, domains } = changed
  if (sample !== undefined) {
    settings.session_recording_sample_rate = Number(sample) === 100 ? null : String(Math.round(Number(sample) * 100) / 10_000)
  }
  if (minimum !== undefined) {
    settings.session_recording_minimum_duration_milliseconds = Number(minimum) === 0 ? null : Math.round(Number(minimum) * 1000)
  }
  if (console !== undefined) settings.capture_console_log_opt_in = console
  if (requests !== undefined) settings.capture_performance_opt_in = requests
  if (canvas !== undefined) {
    settings.session_replay_config = { ...saved.settings?.session_replay_config, record_canvas: canvas }
  }
  if (domains !== undefined) settings.recording_domains = domains.length > 0 ? domains : null
  if (changed.triggerUrls !== undefined) settings.session_recording_url_trigger_config = toRules(changed.triggerUrls)
  if (changed.blockedUrls !== undefined) settings.session_recording_url_blocklist_config = toRules(changed.blockedUrls)
  if (changed.events !== undefined) settings.session_recording_event_trigger_config = changed.events
  if (changed.match !== undefined) settings.session_recording_trigger_match_type_config = changed.match
  if (changed.flag !== undefined) settings.session_recording_linked_flag = changed.flag
  // Without a group in the list, SDKs would record nothing. Null brings the other triggers back.
  if (changed.groups !== undefined) {
    const { groups } = changed
    settings.session_recording_trigger_groups =
      groups === null || groups.length === 0 ? null : { ...saved.settings?.session_recording_trigger_groups, version: 2, groups }
  }
  if (headers !== undefined || bodies !== undefined) {
    settings.session_recording_network_payload_capture_config = {
      ...saved.settings?.session_recording_network_payload_capture_config,
      ...(headers !== undefined && { recordHeaders: headers }),
      ...(bodies !== undefined && { recordBody: bodies }),
    }
  }
  if (MASKING_KEYS.some((name) => changed[name] !== undefined)) {
    settings.session_recording_masking_config = toMasking(changed, saved.settings?.session_recording_masking_config ?? {})
  }
  return {
    ...(changed.enabled !== undefined && { session_recording_opt_in: changed.enabled }),
    ...(changed.retention !== undefined && { replay_retention_days: Number(changed.retention) }),
    ...(Object.keys(settings).length > 0 && { settings }),
  }
}
