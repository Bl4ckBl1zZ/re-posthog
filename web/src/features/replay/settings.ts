import type { RecordingOptions, RecordingSettings, UrlRule } from './api'

const toLines = (text: string) => text.split('\n').map((line) => line.trim()).filter(Boolean)
const toText = (rules: UrlRule[] | null | undefined) => (rules ?? []).map(({ url }) => url).join('\n')
const toRules = (text: string): UrlRule[] => toLines(text).map((url) => ({ url, matching: 'regex' }))

/** The first line that a browser could not read. It would then record nothing, or everything. */
export function badPattern(text: string): string | undefined {
  return toLines(text).find((line) => {
    try {
      new RegExp(line)
      return false
    } catch {
      return true
    }
  })
}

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
    domains: (domains ?? []).join('\n'),
    triggerUrls: toText(triggerUrls),
    blockedUrls: toText(blockedUrls),
    events: events ?? [],
    match: match ?? 'all',
    flag: flag ?? null,
    groups: groups?.groups ?? null,
  }
}

export type Values = ReturnType<typeof toValues>

/** Only what was changed. The objects in it are replaced as a whole, so what else is in them goes along. */
export function toBody(changed: Partial<Values>, saved: Partial<RecordingSettings>): Partial<RecordingSettings> {
  const settings: RecordingOptions = {}
  const { sample, minimum, console, requests, canvas, headers, bodies, maskInputs, maskText, domains } = changed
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
  if (domains !== undefined) {
    const list = toLines(domains)
    settings.recording_domains = list.length > 0 ? list : null
  }
  if (changed.triggerUrls !== undefined) settings.session_recording_url_trigger_config = toRules(changed.triggerUrls)
  if (changed.blockedUrls !== undefined) settings.session_recording_url_blocklist_config = toRules(changed.blockedUrls)
  if (changed.events !== undefined) settings.session_recording_event_trigger_config = changed.events
  if (changed.match !== undefined) settings.session_recording_trigger_match_type_config = changed.match
  if (changed.flag !== undefined) settings.session_recording_linked_flag = changed.flag
  // They are not made here, only removed.
  if (changed.groups === null) settings.session_recording_trigger_groups = null
  if (headers !== undefined || bodies !== undefined) {
    settings.session_recording_network_payload_capture_config = {
      ...saved.settings?.session_recording_network_payload_capture_config,
      ...(headers !== undefined && { recordHeaders: headers }),
      ...(bodies !== undefined && { recordBody: bodies }),
    }
  }
  if (maskInputs !== undefined || maskText !== undefined) {
    const { maskTextSelector: before, ...masking } = saved.settings?.session_recording_masking_config ?? {}
    const selector = maskText ?? before ?? ''
    settings.session_recording_masking_config = {
      ...masking,
      ...(maskInputs !== undefined && { maskAllInputs: maskInputs }),
      ...(selector.trim() !== '' && { maskTextSelector: selector.trim() }),
    }
  }
  return {
    ...(changed.enabled !== undefined && { session_recording_opt_in: changed.enabled }),
    ...(changed.retention !== undefined && { replay_retention_days: Number(changed.retention) }),
    ...(Object.keys(settings).length > 0 && { settings }),
  }
}
