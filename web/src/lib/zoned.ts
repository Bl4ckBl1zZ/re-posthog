/** Time in the time zone of a project, as `<input type="datetime-local">` has it. */

/** `2026-12-22T14:03`. */
export function toLocalInput(value: Date | string, timeZone: string): string {
  const text = new Intl.DateTimeFormat('sv-SE', { dateStyle: 'short', timeStyle: 'short', timeZone })
  return text.format(new Date(value)).replace(' ', 'T')
}

/** The time that a clock in `timeZone` shows as `local`. Of a time that is skipped in spring: an hour later. */
export function fromLocalInput(local: string, timeZone: string): Date {
  const wanted = Date.parse(`${local.slice(0, 16)}:00Z`)
  const shown = (time: number) => Date.parse(`${toLocalInput(new Date(time), timeZone)}:00Z`)
  // Twice, as the offset at the first guess can be that of the other side of a clock change.
  const first = wanted - (shown(wanted) - wanted)
  return new Date(first + (wanted - shown(first)))
}
