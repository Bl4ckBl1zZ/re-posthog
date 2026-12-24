/** Lengths that the server takes. */
export const SNOOZES = [
  { value: '1h', label: '1 hour' },
  { value: '4h', label: '4 hours' },
  { value: '1d', label: '24 hours' },
  { value: '1w', label: '1 week' },
]

/** Those that the server only takes as a time. */
export const inMinutes = (minutes: number, now = Date.now()) => new Date(now + minutes * 60_000).toISOString()
