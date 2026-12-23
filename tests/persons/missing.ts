// Which accepted events may be missing after persons were deleted with their events.

export interface Sent {
  distinctId: string;
  /** Milliseconds, when it was made. */
  at: number;
}

/** Missing events by their id. Only those of a deleted person may be, and only if they were sent before
 * the answer to the deletion: later ones belong to a person that came back. */
export function missing(sent: Map<string, Sent>, stored: Set<string>, deletedAt: Map<string, number>) {
  const allowed: string[] = [];
  const lost: string[] = [];
  for (const [uuid, { distinctId, at }] of sent) {
    if (stored.has(uuid)) continue;
    const until = deletedAt.get(distinctId);
    if (until !== undefined && at <= until) allowed.push(uuid);
    else lost.push(`${uuid} of ${distinctId}, sent ${until === undefined ? "for a person that was not deleted" : `${at - until} ms after the deletion`}`);
  }
  return { allowed, lost };
}
