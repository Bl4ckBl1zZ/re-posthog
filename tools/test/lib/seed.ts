// Accounts, keys and flags, written with SQL into the schema of `migrations/`.
// That needs no API, so it works for the stand-in and for any state of the product.
import { argon2Sync, createHash, randomBytes, randomUUID } from "node:crypto";
import { sleepUntilFresh } from "./wait.ts";

/** Runs SQL in the Postgres of the stack. */
export interface Sql {
  sql(text: string): Promise<string>;
}

export interface Team {
  id: number;
  name: string;
  /** Public token, for SDKs. */
  token: string;
  /** For local evaluation. */
  secretKey: string;
}

export interface Accounts {
  email: string;
  password: string;
  userId: number;
  /** Personal API key with all rights. */
  apiKey: string;
  teams: Team[];
}

export interface Flag {
  key: string;
  active?: boolean;
  filters: {
    groups: { properties?: unknown[]; rollout_percentage?: number | null; variant?: string | null }[];
    multivariate?: { variants: { key: string; rollout_percentage: number }[] };
    payloads?: Record<string, string>;
    aggregation_group_type_index?: number | null;
  };
}

/** The generator checks these two, see tests/src/lib.rs. */
export const LOAD_FLAGS: Flag[] = [
  { key: "lt-half", filters: { groups: [{ properties: [], rollout_percentage: 50 }] } },
  {
    key: "lt-variant",
    filters: {
      groups: [{ properties: [], rollout_percentage: 100 }],
      multivariate: {
        variants: [
          { key: "control", rollout_percentage: 34 },
          { key: "test-a", rollout_percentage: 33 },
          { key: "test-b", rollout_percentage: 33 },
        ],
      },
    },
  },
];

const text = (value: string) => `'${value.replaceAll("'", "''")}'`;
const json = (value: unknown) => `${text(JSON.stringify(value))}::jsonb`;
const hashKey = (key: string) => `sha256$${createHash("sha256").update(key).digest("hex")}`;
const key = (prefix: string) => prefix + randomBytes(24).toString("hex");

export function hashPassword(password: string): string {
  const [salt, memory, passes] = [randomBytes(16), 19456, 2];
  const hash = argon2Sync("argon2id", {
    message: password, nonce: salt, memory, passes, parallelism: 1, tagLength: 32,
  });
  const short = (data: Buffer) => data.toString("base64").replaceAll("=", "");
  return `$argon2id$v=19$m=${memory},t=${passes},p=1$${short(salt)}$${short(hash)}`;
}

// Argon2 is slow on purpose, so all test users share one hash.
const PASSWORD = "correct horse battery staple";
let passwordHash: string | undefined;

/** A new organisation with one owner and a project for each name. */
export async function seedAccounts(stack: Sql, names: string[]): Promise<Accounts> {
  if (!(await stack.sql("SELECT to_regclass('teams');")).trim()) {
    throw new Error("the server is healthy but has not applied its schema, see docs/testing.md, What the product must offer");
  }
  const ids = await stack.sql(`SELECT nextval('test_ids') FROM generate_series(0, ${names.length});`);
  const [userId, ...teamIds] = ids.trim().split("\n").map(Number);
  const organization = randomUUID();
  passwordHash ??= hashPassword(PASSWORD);
  const accounts: Accounts = {
    email: `tester-${userId}@example.test`, password: PASSWORD, userId, apiKey: key("phx_"), teams: [],
  };
  const sql = [
    "BEGIN;",
    `INSERT INTO organizations (id, name, slug) VALUES ('${organization}', 'Test organisation', 'test-${userId}');`,
    `INSERT INTO users (id, email, name, password_hash, email_verified_at, last_organization_id)
     VALUES (${userId}, ${text(accounts.email)}, 'Test User', ${text(passwordHash)}, now(), '${organization}');`,
    `INSERT INTO organization_members (organization_id, user_id, level) VALUES ('${organization}', ${userId}, 15);`,
    `INSERT INTO personal_api_keys (user_id, label, secure_value, scopes)
     VALUES (${userId}, 'tests', ${text(hashKey(accounts.apiKey))}, '{*}');`,
  ];
  names.forEach((name, index) => {
    const team = { id: teamIds[index], name, token: key("phc_").slice(0, 47), secretKey: key("phs_") };
    accounts.teams.push(team);
    sql.push(
      // The main environment of a project has the project's id.
      `INSERT INTO projects (id, organization_id, name) VALUES (${team.id}, '${organization}', ${text(name)});`,
      `INSERT INTO teams (id, project_id, name, api_token, replay_enabled)
       VALUES (${team.id}, ${team.id}, ${text(name)}, ${text(team.token)}, true);`,
      `INSERT INTO team_secret_keys (team_id, label, secure_value, scopes)
       VALUES (${team.id}, 'tests', ${text(hashKey(team.secretKey))}, '{feature_flag:read}');`,
    );
  });
  sql.push(`UPDATE users SET last_team_id = ${teamIds[0]} WHERE id = ${userId};`, "COMMIT;");
  await stack.sql(sql.join("\n"));
  return accounts;
}

export async function seedFlags(stack: Sql, team: Team, flags: Flag[]) {
  const rows = flags.map((flag) => `(${team.id}, ${text(flag.key)}, ${json(flag.filters)}, ${flag.active ?? true})`);
  await stack.sql(`INSERT INTO feature_flags (team_id, key, filters, active) VALUES ${rows.join(",\n")};`);
  await sleepUntilFresh();
}

/** A signed-in session without the sign-in page. Returns the cookie's value. */
export async function seedSession(stack: Sql, userId: number): Promise<string> {
  const secret = randomBytes(32).toString("hex");
  const hash = createHash("sha256").update(secret).digest("hex");
  await stack.sql(
    `INSERT INTO sessions (token_hash, user_id, verified_at, expires_at)
     VALUES ('\\x${hash}', ${userId}, now(), now() + interval '1 day');`,
  );
  return secret;
}
