// What an organisation does not let its members do, tried by a member with a session and with a key.
import type { Client } from "./client.ts";
import { withKey, type Who, type World } from "./world.ts";

/** `member` has an address at example.test, as the owner of the world. */
export async function rules(client: Client, world: World, member: Who, memberKey: string): Promise<{ asked: number; problems: string[] }> {
  const { organization, team, owner, ids } = world;
  const problems: string[] = [];
  let asked = 0;
  const own = `/api/organizations/${organization}/`;
  const project = `/api/projects/${team.id}/`;
  const key = withKey(memberKey);
  const ask = async (what: string, who: Who, method: string, path: string, wanted: number[], body?: object) => {
    asked++;
    const headers = { ...who, ...(body && { "content-type": "application/json" }) };
    const answer = await client.send({ method, path, headers, body: body && JSON.stringify(body) });
    if (!wanted.includes(answer.status)) problems.push(`${what}: ${method} ${path}: ${answer.status} instead of ${wanted.join(" or ")}, ${answer.text.slice(0, 200)}`);
    return answer.text;
  };
  const set = (change: object) => ask("the owner sets the rules", owner, "PATCH", own, [200], change);
  const invite = (name: string, level = 1) => ({ target_email: `${name}-${world.mark}@example.test`, level, send_email: false });
  const links = [`/api/shared/${ids.get("api/shared/{token}")}/`, `/api/shared_recordings/${ids.get("api/shared_recordings/{token}")}`];
  const open = {
    members_can_create_projects: true, members_can_invite: true, members_can_use_personal_api_keys: true,
    members_can_see_org_members: true, allow_publicly_shared_resources: true, allowed_domains: [],
  };
  const closed = Object.fromEntries(Object.entries(open).map(([name, value]) => [name, value === true ? false : value]));

  await set(open);
  await ask("a member who may invite", member, "POST", `${own}invites/`, [201], invite("fine"));
  await ask("a member invites an owner", member, "POST", `${own}invites/`, [403], invite("owner", 15));
  const seen = await ask("a member who may invite", member, "GET", `${own}invites/`, [200]);
  if (seen.includes(`invited-${world.mark}`)) problems.push("a member sees the invites of others");
  const theirs = ids.get("api/organizations/{organization}/invites/{invite}");
  await ask("a member takes back the invite of the owner", member, "DELETE", `${own}invites/${theirs}/`, [403, 404]);
  await ask("a member replaces the invite of the owner", member, "POST", `${own}invites/`, [409], invite("invited"));
  await ask("a member who may use keys", key, "GET", `${project}insights/`, [200]);
  for (const link of links) await ask("a link", {}, "GET", link, [200]);

  await set(closed);
  for (const path of [`${own}projects/`, "/api/projects/"]) await ask("a member makes a project", member, "POST", path, [403], { name: "x" });
  await ask("a member invites", member, "POST", `${own}invites/`, [403], invite("late"));
  await ask("a member sees invites", member, "GET", `${own}invites/`, [403]);
  for (const path of [own, `${project}insights/`, `${project}persons`, `/api/environments/${team.id}/`]) {
    await ask("a key of a member", key, "GET", path, [403]);
  }
  await ask("a key of a member asks", key, "POST", `/api/environments/${team.id}/query/`, [403], { query: { kind: "HogQLQuery", query: "SELECT 1" } });
  const tools = { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "insights-list", arguments: { project_id: team.id } } };
  const answer = await ask("a key of a member with MCP", { ...key, accept: "application/json, text/event-stream" }, "POST", "/mcp", [200, 400, 401, 403], tools);
  if (answer.includes(world.mark)) problems.push("a key of a member reads with MCP");
  await ask("the session of a member", member, "GET", `${project}insights/`, [200]);
  const people = JSON.parse(await ask("a member sees members", member, "GET", `${own}members/`, [200]));
  if (people.results?.length !== 1) problems.push(`a member sees ${people.results?.length} members instead of only themselves`);
  for (const link of links) {
    for (const who of [{}, member]) await ask("a link that is switched off", who, "GET", link, [404]);
  }
  for (const [who, name] of [[member, "a member"], [key, "a key of a member"], [withKey(world.accounts.apiKey), "a key of the owner"]] as const) {
    await ask(`${name} changes the rules`, who, "PATCH", own, [403], open);
  }

  await set({ ...open, allowed_domains: ["example.test"] });
  await ask("somebody of the domain", member, "GET", `${project}insights/`, [200]);
  await ask("an invite to another domain", owner, "POST", `${own}invites/`, [400], { target_email: "x@example.com" });
  return { asked, problems };
}

/** After the address of the member has changed to one of another domain. */
export async function otherDomain(client: Client, { organization, team }: World, member: Who, memberKey: string): Promise<string[]> {
  const problems: string[] = [];
  for (const who of [member, withKey(memberKey)]) {
    for (const path of [`/api/organizations/${organization}/`, `/api/projects/${team.id}/insights/`, `/api/environments/${team.id}/`]) {
      const { status, text } = await client.send({ method: "GET", path, headers: who });
      if (status !== 403) problems.push(`somebody of another domain: GET ${path}: ${status} instead of 403, ${text.slice(0, 200)}`);
    }
  }
  return problems;
}
