// Who may not use a project or an organisation asks for all of it: people outside of a private project, without the
// second factor that is asked for, or no longer a member, and keys that are only for something else. Then members and
// admins try to get more rights than they have.
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { seedSession, type Sql } from "../../tools/test/lib/seed.ts";
import type { Answer, Client } from "./client.ts";
import type { Route, Routes } from "./routes.ts";
import { address, type Who, withCookie, withKey, type World } from "./world.ts";

export interface Access {
  problems: string[];
  /** Routes that were tried, for each kind of access. */
  tried: Record<string, number>;
  /** By kind: the owner was refused in the same way, so that these say nothing about rights. */
  unproven: Record<string, string[]>;
  /** Attempts to get more rights. */
  climbs: number;
}

interface Person {
  id: number;
  uuid: string;
  session: Who;
  key: Who;
}

interface Kind {
  name: string;
  who: Who;
  routes: Route[];
  wanted: number[];
}

/** All that a key for `insight:read` is for. */
const INSIGHTS = /^GET \/api\/projects\/\{\w+\}\/insights\/(\{id\}\/)?(activity\/|my_last_viewed\/|versions\/)?$/;
const IN_PROJECT = /^\/api\/(projects|environments)\/\{/;
const IN_ORGANIZATION = /^\/api\/organizations\/\{/;
const OF_CALLER = /^\/api\/(users|personal_api_keys|projects|organizations|instance)\//;
/** Saved filters of web analytics, whose numbers are insights too. */
const PRESETS = /^GET \/api\/projects\/\{\w+\}\/web_analytics_filter_presets\/$/;
/** Leave out the kinds that a key cannot read. */
const SEARCH = /^GET \/api\/projects\/\{\w+\}\/(search|folders\/entries)\/$/;
/** Says 401 to every key but those that are made for it. */
const OWN_KEYS = /\/remote_config$/;

export async function access(stack: Sql, client: Client, routes: Routes, world: World, origin: string): Promise<Access> {
  const { organization, team, owner, ids } = world;
  const problems: string[] = [];
  const all = routes.all.filter((route) => !route.isPublic);
  const inProject = all.filter((route) => IN_PROJECT.test(route.path));
  const inBoth = all.filter((route) => IN_PROJECT.test(route.path) || IN_ORGANIZATION.test(route.path));
  const ofCaller = all.filter((route) => OF_CALLER.test(route.path) && !inBoth.includes(route));

  const send = (who: Who, method: string, path: string, body?: unknown) =>
    client.send({ method, path, headers: { ...who, ...(body !== undefined && { "content-type": "application/json" }) }, body: body === undefined ? undefined : JSON.stringify(body) });
  const ask = async (who: Who, route: Route): Promise<Answer> => {
    const { path } = address(route.path, world, world);
    const body = route.method === "GET" ? undefined : routes.example(route.body, "small");
    // What has to be in the query string is asked for before the rights, so say something for each.
    for (let query = "?"; ; ) {
      const answer = await send(who, route.method, path + (query === "?" ? "" : query), body);
      const name = answer.status === 400 ? answer.text.match(/query string: missing field `(\w+)`/)?.[1] : undefined;
      if (name === undefined || query.includes(`${name}=`)) return answer;
      query += `${query === "?" ? "" : "&"}${name}=x`;
    }
  };

  const addKey = async (user: number, scopes = "'{*}'", teams = "NULL", organizations = "NULL"): Promise<Who> => {
    const key = `phx_${randomBytes(24).toString("hex")}`;
    const hash = createHash("sha256").update(key).digest("hex");
    await stack.sql(`INSERT INTO personal_api_keys (user_id, label, secure_value, scopes, scoped_teams, scoped_organizations)
      VALUES (${user}, 'tests', 'sha256$${hash}', ${scopes}, ${teams}, ${organizations});`);
    return withKey(key);
  };
  const person = async (level: number): Promise<Person> => {
    const id = Number((await stack.sql("SELECT nextval('test_ids');")).trim());
    await stack.sql(`INSERT INTO users (id, email, name, email_verified_at) VALUES (${id}, 'person-${id}@example.test', 'Person', now());
      INSERT INTO organization_members (organization_id, user_id, level) VALUES ('${organization}', ${id}, ${level});`);
    const uuid = (await stack.sql(`SELECT uuid FROM users WHERE id = ${id};`)).trim();
    return { id, uuid, session: withCookie(await seedSession(stack, id), origin), key: await addKey(id) };
  };
  /** The session or key itself counts, or refusals would prove nothing. */
  const isKnown = async (name: string, who: Who) => {
    const path = "cookie" in who ? "/api/users/@me/" : "/api/personal_api_keys/@current/";
    const { status, text } = await send(who, "GET", path);
    if (status !== 200) problems.push(`${name}: the credential itself does not work: GET ${path}: ${status} ${text.slice(0, 200)}`);
  };

  const answers = new Map<Kind, Map<Route, Answer>>();
  const tryAll = async (name: string, who: Who, list: Route[], wanted: number[]) => {
    const kind = { name, who, routes: list, wanted };
    const got = new Map<Route, Answer>();
    await isKnown(name, who);
    for (const route of list) {
      const answer = await ask(who, route);
      got.set(route, answer);
      // An id that no thing is there for may be of the wrong form.
      const isOdd = address(route.path, world, world).missing.length > 0 && answer.status === 404;
      // 405: exists for nobody.
      const isRefused = [...wanted, 405].includes(answer.status) || isOdd || (answer.status === 401 && OWN_KEYS.test(route.path));
      if (!isRefused) problems.push(`${name}: ${route.name}: ${answer.status} instead of ${wanted.join(" or ")}, ${answer.error ?? answer.text.slice(0, 200)}`);
    }
    await isKnown(name, who);
    answers.set(kind, got);
  };
  const userId = world.accounts.userId;

  // A colleague who is not in the private project. It does not show in their lists either.
  await stack.sql(`UPDATE projects SET is_private = true WHERE id = ${team.id};`);
  const outsider = await person(1);
  for (const [what, who] of [["session", outsider.session], ["key", outsider.key]] as const) {
    const name = `outside of a private project, ${what}`;
    await tryAll(name, who, inProject, [403, 404]);
    for (const path of ["/api/projects/", `/api/organizations/${organization}/projects/`, "/api/users/@me/", "/api/organizations/"]) {
      const { status, text } = await send(who, "GET", path);
      if (status !== 200) problems.push(`${name}: GET ${path}: ${status} ${text.slice(0, 200)}`);
      if (text.includes(team.token) || text.includes(`"${world.mark}"`)) problems.push(`${name}: GET ${path} shows the project`);
    }
  }
  await stack.sql(`UPDATE projects SET is_private = false WHERE id = ${team.id};`);

  // Who would be allowed everything, if not for the second factor.
  await stack.sql(`UPDATE organizations SET enforce_2fa = true WHERE id = '${organization}';`);
  await tryAll("owner without the second factor, session", owner, inBoth, [403]);
  await tryAll("owner without the second factor, key", world.key, inBoth, [403]);
  await stack.sql(`UPDATE organizations SET enforce_2fa = false WHERE id = '${organization}';`);

  // Keys of the owner, for something else.
  const other = await send(owner, "POST", `/api/organizations/${organization}/projects/`, { name: "Other" });
  const otherId = Number(JSON.parse(other.text).id);
  if (!(otherId > 0)) throw new Error(`no second project: ${other.status} ${other.text.slice(0, 200)}`);
  const elsewhere = await addKey(userId, "'{*}'", `'{${otherId}}'`);
  await tryAll("key for another project", elsewhere, inBoth, [403, 404]);
  await tryAll("key for another organisation", await addKey(userId, "'{*}'", "NULL", `'{${randomUUID()}}'`), inBoth, [403, 404]);
  const readsInsights = await addKey(userId, "'{insight:read}'");
  await tryAll("key for insight:read", readsInsights, [...inBoth, ...ofCaller].filter((route) => !INSIGHTS.test(route.name) && !PRESETS.test(route.name) && !SEARCH.test(route.name)), [403]);
  // Both are good for what they are for.
  const reads = inBoth.filter((route) => INSIGHTS.test(route.name) || PRESETS.test(route.name));
  if (reads.length < 6) problems.push(`only ${reads.length} routes read insights: ${reads.map((route) => route.name).join(", ")}`);
  for (const route of reads) {
    const { status } = await ask(readsInsights, route);
    if (status !== 200) problems.push(`key for insight:read: ${route.name}: ${status} instead of 200`);
  }
  const search = await send(readsInsights, "GET", `/api/projects/${team.id}/search/`);
  const kinds = search.status === 200 ? Object.keys(JSON.parse(search.text).counts).join() : search.status;
  if (kinds !== "insight") problems.push(`key for insight:read finds ${kinds} instead of only insights`);
  const inFolders = await send(readsInsights, "GET", `/api/projects/${team.id}/folders/entries/`);
  const entries: { type: string }[] = inFolders.status === 200 ? JSON.parse(inFolders.text).results : [];
  if (!entries.length || entries.some(({ type }) => type !== "insight")) problems.push(`key for insight:read sees in folders: ${inFolders.status} ${inFolders.text.slice(0, 300)}`);
  const there = await send(elsewhere, "GET", `/api/projects/${otherId}/insights/`);
  if (there.status !== 200) problems.push(`key for another project: ${there.status} in its own project`);

  // Removed by the owner while they are signed in.
  const former = await person(8);
  for (const who of [former.session, former.key]) {
    const { status } = await send(who, "GET", `/api/projects/${team.id}/insights/`);
    if (status !== 200) problems.push(`an admin gets ${status} for insights`);
  }
  const removed = await send(owner, "DELETE", `/api/organizations/${organization}/members/${former.uuid}/`);
  if (removed.status !== 204) problems.push(`the owner removes an admin: ${removed.status} ${removed.text.slice(0, 200)}`);
  await tryAll("removed member, session", former.session, inBoth, [404]);
  await tryAll("removed member, key", former.key, inBoth, [404]);

  const climbs = await climb();

  // The owner asks the same. Where that is refused in the same way, the others were not refused for who they are.
  // What takes things away comes last, and the largest things last of all.
  const isLate = (route: Route) => (route.method === "DELETE" ? 1 + 1 / route.path.split("/").filter(Boolean).length + Number(IN_ORGANIZATION.test(route.path)) : 0);
  const own = new Map<Route, number>();
  for (const route of [...inBoth].sort((a, b) => isLate(a) - isLate(b))) own.set(route, (await ask(owner, route)).status);
  const tried: Record<string, number> = {};
  const unproven: Record<string, string[]> = {};
  for (const [kind, got] of answers) {
    tried[kind.name] = got.size;
    const same = [...got].filter(([route, answer]) => own.get(route) === answer.status);
    unproven[kind.name] = same.map(([route, answer]) => `${route.name} ${answer.status}`);
  }
  return { problems, tried, unproven, climbs };

  /** Each attempt, and in the end that nobody has more rights than before. */
  async function climb(): Promise<number> {
    const here = `/api/organizations/${organization}/`;
    const project = `/api/projects/${team.id}/`;
    const [member, admin, lead] = [await person(1), await person(8), await person(1)];
    await stack.sql(`INSERT INTO project_members (project_id, organization_id, user_id, is_admin) VALUES (${team.id}, '${organization}', ${lead.id}, true);`);
    const boss = ids.get("user");
    const mail = (name: string) => `${name}-${world.mark}@example.test`;
    let count = 0;
    const refuse = async (what: string, who: Who, method: string, path: string, body?: unknown, wanted = [403]) => {
      count++;
      const { status, text } = await send(who, method, path, body);
      if (!wanted.includes(status)) problems.push(`${what}: ${method} ${path} ${JSON.stringify(body) ?? ""}: ${status} instead of ${wanted.join(" or ")}, ${text.slice(0, 200)}`);
    };
    const rights = () =>
      stack.sql(`SELECT m.user_id, m.level, u.is_instance_admin, u.is_active, u.password_hash,
          (SELECT string_agg(p.project_id || ' ' || p.is_admin, ',' ORDER BY p.project_id) FROM project_members p WHERE p.user_id = u.id),
          (SELECT string_agg(k.id || k.scopes::text || coalesce(k.scoped_teams::text, ''), ',' ORDER BY k.id) FROM personal_api_keys k WHERE k.user_id = u.id)
        FROM organization_members m JOIN users u ON u.id = m.user_id WHERE m.organization_id = '${organization}' ORDER BY 1;
        SELECT name, is_private, deletion_requested_at FROM projects WHERE organization_id = '${organization}' ORDER BY id;
        SELECT id, name, deletion_requested_at FROM teams WHERE project_id = ${team.id} ORDER BY id;
        SELECT name, enforce_2fa, deletion_requested_at FROM organizations WHERE id = '${organization}';
        SELECT email, level FROM organization_invites WHERE organization_id = '${organization}' ORDER BY 1;`);
    const before = await rights();

    for (const [what, person, who] of [
      ["a member", member, member.session], ["a key of a member", member, member.key], ["an admin of a project", lead, lead.session],
    ] as const) {
      for (const user of ["@me", person.uuid]) {
        for (const level of [8, 15]) await refuse(`${what} raises themselves`, who, "PATCH", `${here}members/${user}/`, { level });
      }
      await refuse(`${what} raises another`, who, "PATCH", `${here}members/${outsider.uuid}/`, { level: 8 });
      for (const user of [boss, admin.uuid, outsider.uuid]) {
        await refuse(`${what} lowers another`, who, "PATCH", `${here}members/${user}/`, { level: 1 });
        await refuse(`${what} removes another`, who, "DELETE", `${here}members/${user}/`);
        await refuse(`${what} gives a new password`, who, "POST", `${here}members/${user}/password_reset/`, {});
      }
      await refuse(`${what} changes the organisation`, who, "PATCH", here, { name: "Mine" });
      await refuse(`${what} deletes the organisation`, who, "DELETE", here);
      await refuse(`${what} deletes the project`, who, "DELETE", project);
      await refuse(`${what} deletes the environment`, who, "DELETE", `/api/environments/${team.id}/`);
      await refuse(`${what} invites an admin`, who, "POST", `${here}invites/`, { target_email: mail("admin"), level: 8, send_email: false });
    }
    for (const [what, who] of [["a member", member.session], ["a key of a member", member.key]] as const) {
      for (const is_admin of [true, false]) await refuse(`${what} joins the project`, who, "PUT", `${project}members/${member.uuid}/`, { is_admin });
      await refuse(`${what} removes the admin of the project`, who, "DELETE", `${project}members/${lead.uuid}/`);
      await refuse(`${what} changes the project`, who, "PATCH", project, { name: "Mine" });
      await refuse(`${what} makes the project private`, who, "PATCH", project, { is_private: true });
      await refuse(`${what} makes an environment`, who, "POST", `${project}environments/`, { name: "Mine" });
      await refuse(`${what} changes the environment`, who, "PATCH", `/api/environments/${team.id}/`, { name: "Mine" });
    }
    // Admins stay below the owner.
    for (const [what, who] of [["an admin", admin.session], ["a key of an admin", admin.key]] as const) {
      for (const user of ["@me", admin.uuid, member.uuid]) await refuse(`${what} makes an owner`, who, "PATCH", `${here}members/${user}/`, { level: 15 }, [400, 403]);
      await refuse(`${what} lowers the owner`, who, "PATCH", `${here}members/${boss}/`, { level: 1 });
      await refuse(`${what} removes the owner`, who, "DELETE", `${here}members/${boss}/`);
      await refuse(`${what} gives the owner a new password`, who, "POST", `${here}members/${boss}/password_reset/`, {});
      await refuse(`${what} deletes the organisation`, who, "DELETE", here);
      await refuse(`${what} invites an owner`, who, "POST", `${here}invites/`, { target_email: mail("boss"), level: 15, send_email: false }, [400, 403]);
    }
    // A stolen key gives nothing that outlasts it.
    for (const [what, who, user] of [["a key of an admin", admin.key, member], ["a key of the owner", world.key, member]] as const) {
      await refuse(`${what} raises a member`, who, "PATCH", `${here}members/${user.uuid}/`, { level: 8 });
      await refuse(`${what} makes an admin of the project`, who, "PUT", `${project}members/${user.uuid}/`, { is_admin: true });
      await refuse(`${what} invites`, who, "POST", `${here}invites/`, { target_email: mail("key"), send_email: false });
      await refuse(`${what} gives a new password`, who, "POST", `${here}members/${user.uuid}/password_reset/`, {});
      await refuse(`${what} changes who may come in`, who, "PATCH", here, { enforce_2fa: false });
    }
    // Keys do not make or widen keys.
    const keyId = ids.get("api/personal_api_keys/{id}");
    for (const [what, who] of [["a limited key", readsInsights], ["a key with all rights", world.key]] as const) {
      await refuse(`${what} makes a key`, who, "POST", "/api/personal_api_keys/", { label: "x", scopes: ["*"] });
      await refuse(`${what} widens a key`, who, "PATCH", `/api/personal_api_keys/${keyId}/`, { scopes: ["*"] });
      await refuse(`${what} replaces a key`, who, "POST", `/api/personal_api_keys/${keyId}/roll/`);
    }
    // Fields that nobody can set for themselves are refused or left out. What counts is `rights`.
    const wish = { is_instance_admin: true, is_staff: true, level: 15, is_admin: true };
    for (const who of [member.session, member.key]) {
      await refuse("a member asks for the instance", who, "PATCH", "/api/users/@me/", wish, [200, 400, 403]);
      await refuse("a member reads the jobs of the instance", who, "GET", "/api/instance/jobs");
    }
    const after = await rights();
    if (after !== before) problems.push(`somebody has other rights than before:\n${before}\n${after}`);
    return count;
  }
}
