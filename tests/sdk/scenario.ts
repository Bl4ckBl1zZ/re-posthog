// The flags of the tests, and what each user must get.
import { createHash } from "node:crypto";
import type { Flag } from "../../tools/test/lib/seed.ts";

export const FLAGS: Flag[] = [
  { key: "half", filters: { groups: [{ properties: [], rollout_percentage: 50 }], payloads: { true: '{"size":1}' } } },
  {
    key: "variant",
    filters: {
      groups: [{ properties: [], rollout_percentage: 80 }],
      multivariate: {
        variants: [
          { key: "control", rollout_percentage: 50 },
          { key: "test", rollout_percentage: 50 },
        ],
      },
      payloads: { control: '"plain text"', test: '{"colour":"blue","list":[1,2]}' },
    },
  },
  {
    key: "pro-only",
    filters: {
      groups: [{ properties: [{ key: "plan", type: "person", operator: "exact", value: ["pro"] }], rollout_percentage: 100 }],
    },
  },
  {
    key: "company-half",
    filters: { groups: [{ properties: [], rollout_percentage: 50 }], aggregation_group_type_index: 0 },
  },
  { key: "switched-off", active: false, filters: { groups: [{ properties: [], rollout_percentage: 100 }] } },
];

export function hash(key: string, identifier: string, salt = ""): number {
  const digest = createHash("sha1").update(`${key}.${identifier}${salt}`).digest("hex");
  return Number(BigInt(`0x${digest.slice(0, 15)}`)) / 0xfffffffffffffff;
}

export type FlagValue = boolean | string;

/** docs/compat/sdk/flags.md, for the features used above. */
export function expectedFlag(key: string, user: string, plan?: string, company?: string): { value: FlagValue; payload: unknown } {
  const flag = FLAGS.find((flag) => flag.key === key);
  if (!flag) throw new Error(`no flag ${key}`);
  const none = { value: false, payload: null };
  if (flag.active === false) return none;
  const { groups: [condition], multivariate, payloads = {}, aggregation_group_type_index: group } = flag.filters;
  if (condition.properties?.length && plan !== "pro") return none;
  const identifier = group === undefined ? user : company;
  if (identifier === undefined) return none;
  const rollout = condition.rollout_percentage ?? 100;
  if (rollout < 100 && hash(key, identifier) > rollout / 100) return none;
  let value: FlagValue = true;
  let end = 0;
  for (const variant of multivariate?.variants ?? []) {
    end += variant.rollout_percentage / 100;
    if (hash(key, identifier, "variant") < end) {
      value = variant.key;
      break;
    }
  }
  const payload = payloads[String(value)];
  return { value, payload: payload === undefined ? null : JSON.parse(payload) };
}

/** What a client program reports, one JSON object per line. */
export type Line =
  /** This call was made: exactly one such event must arrive. */
  | { sent: { event: string; distinct_id: string; properties?: Record<string, unknown>; timestamp?: string } }
  /** No event with this name may arrive. */
  | { forbidden: string }
  | { flag: { how: "server" | "local" | "browser"; key: string; user: string; plan?: string; company?: string; value: unknown; payload?: unknown } }
  /** A flag asked while the server refuses. It must fall back without an error. */
  | { unavailable: unknown }
  | { person: { distinct_id: string; properties: Record<string, unknown> } }
  /** All these ids are one person. */
  | { same: string[] }
  | { group: { key: string; properties: Record<string, unknown> } }
  | { done: true };
