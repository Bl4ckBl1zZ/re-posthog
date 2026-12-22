import { setTimeout as sleep } from "node:timers/promises";

/** The product may cache teams and flags for some seconds ("Changes show within
 * seconds", crates/core/src/teams.rs). */
export const sleepUntilFresh = () => sleep(Number(process.env.CACHE_SECONDS ?? 3) * 1000);
