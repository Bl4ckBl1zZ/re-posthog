import type { RecordingOptions, RecordingSettings } from './api'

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
  } = settings ?? {}
  return {
    enabled: session_recording_opt_in ?? false,
    retention: String(replay_retention_days ?? 30),
    sample: String(Math.round(Number(rate ?? 1) * 100)),
    minimum: String((minimum ?? 0) / 1000),
    console: console ?? false,
    requests: requests ?? false,
    canvas: replay?.record_canvas ?? false,
    headers: network?.recordHeaders ?? false,
    bodies: network?.recordBody ?? false,
    maskInputs: masking?.maskAllInputs ?? true,
    maskText: masking?.maskTextSelector ?? '',
    domains: (domains ?? []).join('\n'),
  }
}

type Values = ReturnType<typeof toValues>

/** Only what was changed. The objects in it are replaced as a whole, so what else is in them goes along. */
export function toBody(changed: Partial<Values>, saved: Partial<RecordingSettings>): Partial<RecordingSettings> {
  const settings: RecordingOptions = {}
  const { sample, minimum, console, requests, canvas, headers, bodies, maskInputs, maskText, domains } = changed
  if (sample !== undefined) {
    settings.session_recording_sample_rate = Number(sample) === 100 ? null : (Number(sample) / 100).toFixed(2)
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
    const list = domains.split('\n').map((line) => line.trim()).filter(Boolean)
    settings.recording_domains = list.length > 0 ? list : null
  }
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
