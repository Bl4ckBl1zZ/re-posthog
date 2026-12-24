// What people do from start to end, on the real server, where no other file has it: every kind of insight, tiles that are
// moved, files, an error that is assigned, a flag with its history, somebody who is only a member, and an app that connects.
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import type { Locator, Page } from "@playwright/test";
import { ask, fill } from "../filled.ts";
import { seedSession } from "../../../tools/test/lib/seed.ts";
import { expect, test } from "../watched.ts";

const heading = (page: Page, name: string | RegExp) => page.getByRole("heading", { level: 1, name });
const KINDS = ["Trends", "Funnels", "Retention", "Paths", "Stickiness", "Lifecycle"];

async function middle(locator: Locator) {
  const { x, y, width, height } = (await locator.boundingBox())!;
  return { x: x + width / 2, y: y + height / 2 };
}

async function drag(page: Page, from: { x: number; y: number }, to: { x: number; y: number }) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + (to.x - from.x) / 2, from.y + (to.y - from.y) / 2, { steps: 8 });
  await page.mouse.move(to.x, to.y, { steps: 8 });
  await page.mouse.up();
}

for (const kind of KINDS) {
  test(`${kind}: made, saved, opened again, changed and deleted`, async ({ page, data }) => {
    test.setTimeout(60_000);
    await data.shop(12);
    await page.goto(`/project/${data.team.id}/insights/new`);
    await page.getByRole("button", { name: kind, exact: true }).click();
    if (kind === "Funnels") {
      // A funnel begins with one step, and needs two.
      await page.getByRole("button", { name: "Add step" }).click();
      await expect(page.locator("input:focus")).toBeVisible();
      await page.keyboard.type("item added");
      await page.getByRole("option", { name: "item added", exact: true }).click();
    }
    await page.getByRole("heading", { level: 1 }).getByRole("button").click();
    const name = page.getByRole("textbox", { name: "Name", exact: true });
    await name.fill(`Our ${kind}`);
    await name.press("Enter");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    const edit = page.getByRole("link", { name: "Edit", exact: true });
    await expect(edit).toBeVisible();
    await page.reload();
    await expect(heading(page, `Our ${kind}`)).toBeVisible();
    await expect(page.getByRole("figure").or(page.getByRole("main").getByRole("table")).first()).toBeVisible();
    await edit.click();
    await page.getByRole("button", { name: /^Date range/ }).first().click();
    await page.getByText("Last 14 days", { exact: true }).last().click();
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(edit).toBeVisible();
    const [insight] = (await ask(data, "GET", "insights/?search=Our")).results;
    expect(insight.query.source.dateRange.date_from).toBe("-14d");
    await ask(data, "PATCH", `insights/${insight.id}/`, { deleted: true });
  });
}

test("tiles are dragged, resized, coloured and put back", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  await data.shop(12);
  const query = { kind: "InsightVizNode", source: { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "$pageview" }], dateRange: { date_from: "-14d" } } };
  const made = [];
  for (const name of ["Visits", "Views"]) made.push(await ask(data, "POST", "insights/", { name, saved: true, query }));
  const dashboard = await ask(data, "POST", "dashboards/", { name: "Moving", tiles: made.map(({ id }, index) => ({ insight: id, layouts: { sm: { x: index * 6, y: 0, w: 6, h: 5 } } })) });
  const place = async (name: string) => {
    const { tiles } = await ask(data, "GET", `dashboards/${dashboard.id}/?basic=true`);
    const tile = tiles.find((one: { insight?: { name: string } }) => one.insight?.name === name);
    return { ...(tile.layouts.sm as { x: number; y: number; w: number; h: number }), color: tile.color as string | null };
  };
  await page.goto(`/project/${data.team.id}/dashboard/${dashboard.id}`);
  const tile = page.locator(".react-grid-item", { hasText: "Visits" });
  await expect(tile.getByRole("figure")).toBeVisible();
  const box = (await tile.boundingBox())!;
  const handle = await middle(tile.locator(".dashboard-tile-handle"));
  await drag(page, handle, { x: handle.x + box.width, y: handle.y + 10 });
  await expect.poll(async () => (await place("Visits")).x).toBe(6);
  await page.waitForTimeout(400);
  const edge = await middle(tile.locator(".react-resizable-handle-s"));
  await drag(page, edge, { x: edge.x, y: edge.y + (box.height * 2) / 5 });
  await expect.poll(async () => (await place("Visits")).h).toBe(7);
  await shot("dashboard-moved", { phone: false });
  await page.keyboard.press("Control+z");
  await expect.poll(async () => (await place("Visits")).h).toBe(5);
  await page.keyboard.press("Control+z");
  await expect.poll(async () => (await place("Visits")).x).toBe(0);

  await page.getByRole("button", { name: "Options of Visits" }).click();
  await page.getByRole("menuitem", { name: "Remove from dashboard" }).click();
  await expect(tile).toHaveCount(0);
  await page.getByRole("button", { name: "Undo" }).first().click();
  await expect(tile).toBeVisible();
  await expect.poll(async () => (await place("Visits")).x).toBe(0);
});

test("an insight and a dashboard are saved as files", async ({ page, data }) => {
  test.setTimeout(90_000);
  const made = await fill(data);
  await page.goto(`/project/${data.team.id}/insights/${made.insight}`);
  await expect(page.getByRole("figure").first()).toBeVisible();
  const file = async (format: string) => {
    await page.getByRole("main").getByRole("button", { name: "Export", exact: true }).first().click();
    const [saved] = await Promise.all([page.waitForEvent("download"), page.getByRole("menuitem", { name: format, exact: true }).click()]);
    return { name: saved.suggestedFilename(), bytes: readFileSync(await saved.path()) };
  };
  const csv = await file("CSV");
  expect(csv.name).toMatch(/\.csv$/);
  expect(csv.bytes.toString("utf8")).toMatch(/Chrome[\s\S]*Firefox|Firefox[\s\S]*Chrome/);
  const xlsx = await file("XLSX");
  expect(xlsx.name).toMatch(/\.xlsx$/);
  expect(xlsx.bytes.subarray(0, 2).toString()).toBe("PK");
  const png = await file("PNG");
  expect(png.name).toMatch(/\.png$/);
  expect(png.bytes.readUInt32BE(16)).toBeGreaterThan(400);

  await page.addInitScript(() => {
    // A window for printing would stop the test. What would be on the paper is kept instead.
    const { contentWindow } = Object.getOwnPropertyDescriptors(HTMLIFrameElement.prototype);
    Object.defineProperty(HTMLIFrameElement.prototype, "contentWindow", {
      ...contentWindow,
      get(this: HTMLIFrameElement) {
        const view = contentWindow!.get!.call(this) as Window | null;
        if (view && this.style.visibility === "hidden") view.print = () => void (document.body.dataset.printed = view.document.title);
        return view;
      },
    });
  });
  await page.goto(`/project/${data.team.id}/dashboard/${made.dashboard}`);
  await expect(page.getByRole("figure").first()).toBeVisible();
  const open = page.getByRole("button", { name: "Open the panel with actions and details" });
  const save = page.getByRole("button", { name: "Export as PNG" });
  await expect(open.or(save).first()).toBeVisible();
  if (await open.isVisible()) await open.click();
  const [picture] = await Promise.all([page.waitForEvent("download"), save.click()]);
  expect(readFileSync(await picture.path()).readUInt32BE(20)).toBeGreaterThan(200);
  await page.getByRole("button", { name: "Export as PDF" }).click();
  await expect.poll(() => page.evaluate(() => document.body.dataset.printed)).toBe("Shop overview");
});

test("an error is assigned, resolved, and says who did it", async ({ page, data, shot }) => {
  test.setTimeout(120_000);
  const made = await fill(data);
  const issue = `/project/${data.team.id}/error_tracking/${made.issue}`;
  await page.goto(issue);
  await expect(heading(page, /TypeError/)).toBeVisible();
  await page.getByRole("button", { name: "Assignee: Unassigned" }).click();
  await page.getByRole("menuitemradio", { name: "Test User" }).click();
  await expect(page.getByRole("button", { name: "Assignee: Test User" })).toBeVisible();
  await page.getByRole("button", { name: "Resolve" }).click();
  await expect(page.getByRole("button", { name: "Status: Resolved" })).toBeVisible();
  await page.reload();
  await expect(page.getByRole("button", { name: "Assignee: Test User" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Status: Resolved" })).toBeVisible();
  await shot("issue-assigned");
  const { results } = await ask(data, "GET", `activity_log/?scope=ErrorTrackingIssue&item_id=${made.issue}`);
  expect(JSON.stringify(results)).toMatch(/assign/i);
});

test("a flag is changed, and its history says how", async ({ page, data, shot }) => {
  test.setTimeout(60_000);
  const flag = await ask(data, "POST", "feature_flags/", { key: "new-cart", name: "A new cart", active: true, filters: { groups: [{ properties: [], rollout_percentage: 20 }] } });
  const path = `/project/${data.team.id}/feature_flags/${flag.id}`;
  await page.goto(path);
  await page.getByRole("link", { name: "Edit", exact: true }).click();
  await page.getByLabel("Rollout percentage", { exact: true }).fill("60");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`${flag.id}$`));
  await expect(page.getByText(/60\s?%/).first()).toBeVisible();
  await page.goto(`${path}?tab=history`);
  await page.getByRole("button", { name: "Expand activity details" }).first().click();
  const difference = page.getByRole("group", { name: "Old and new value" }).first();
  await expect(difference).toContainText(/removed:\s*"rollout_percentage": 20/);
  await expect(difference).toContainText(/added:\s*"rollout_percentage": 60/);
  await shot("flag-history");
  const { feature_flags: _, ...after } = await ask(data, "GET", `feature_flags/${flag.id}/`);
  expect(after.filters.groups[0].rollout_percentage).toBe(60);
});

test("many flags are tagged, archived and deleted at once, and the page says which were left out", async ({ page, data }) => {
  test.setTimeout(60_000);
  const made: Record<string, number> = {};
  const all = { groups: [{ properties: [], rollout_percentage: 100 }] };
  for (const key of ["one", "two", "three"]) made[key] = (await ask(data, "POST", "feature_flags/", { key, name: key, active: true, filters: all })).id;
  await ask(data, "POST", "experiments/", { name: "Runs", feature_flag_key: "in-use", start_date: new Date().toISOString() });
  // The link has the key and the name of the flag.
  const row = (key: string) => page.getByRole("row").filter({ has: page.getByRole("link", { name: new RegExp(`^${key} `) }) });
  const pick = async (...keys: string[]) => {
    for (const key of keys) await row(key).getByRole("checkbox", { name: "Select this row" }).click();
  };
  const press = (name: string) => page.getByRole("button", { name, exact: true }).click();
  await page.goto(`/project/${data.team.id}/feature_flags`);

  await pick("one", "two");
  await press("Update tags");
  const tags = page.getByRole("dialog", { name: "Update tags of 2 flags" });
  await tags.getByRole("combobox", { name: "Tags" }).fill("spring");
  await page.keyboard.press("Enter");
  // The list of tags lies over the buttons until it closes.
  await tags.getByRole("heading").click();
  await tags.getByRole("button", { name: "Update tags" }).click();
  await expect(page.getByText("Tags of 2 flags updated")).toBeVisible();
  await expect(tags).toHaveCount(0);
  for (const key of ["one", "two"]) expect((await ask(data, "GET", `feature_flags/${made[key]}/`)).tags).toEqual(["spring"]);
  expect((await ask(data, "GET", `feature_flags/${made.three}/`)).tags).toEqual([]);

  await pick("three");
  await press("Archive selected");
  await page.getByRole("dialog", { name: "Archive 1 flag?" }).getByRole("button", { name: "Archive", exact: true }).click();
  await expect(page.getByText("1 flag archived")).toBeVisible();
  await expect(row("three")).toHaveCount(0);
  expect(await ask(data, "GET", `feature_flags/${made.three}/`)).toMatchObject({ active: false, archived: true });

  // An experiment that runs needs one of them.
  await pick("one", "two", "in-use");
  await press("Delete selected");
  await page.getByRole("alertdialog", { name: "Delete 3 feature flags?" }).getByRole("button", { name: "Delete", exact: true }).click();
  const result = page.getByRole("dialog", { name: "2 flags deleted" });
  await expect(result.getByText("1 flag not changed")).toBeVisible();
  await expect(result.getByRole("listitem")).toHaveText(/^in-use .*running experiment/);
  await result.getByRole("button", { name: "Undo" }).click();
  await expect(result).toHaveCount(0);
  for (const key of ["one", "two", "in-use"]) await expect(row(key)).toBeVisible();
});

test("the persons of a list join a cohort that exists", async ({ page, data }) => {
  test.setTimeout(90_000);
  await data.shop(12);
  const cohort = await ask(data, "POST", "cohorts/", { name: "Hand-picked", is_static: true, csv: "distinct_id\nshopper-1" });
  await page.goto(`/project/${data.team.id}/persons?q=${encodeURIComponent("Shopper 4")}`);
  await expect(page.getByRole("button", { name: "Shopper 4", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Save as cohort" }).click();
  const dialog = page.getByRole("dialog", { name: "Save as cohort" });
  await dialog.getByRole("radio", { name: "A cohort that exists already" }).click();
  await dialog.getByRole("combobox", { name: "Cohort" }).click();
  await page.getByRole("option", { name: "Hand-picked" }).click();
  await dialog.getByRole("button", { name: "Add to cohort" }).click();
  await page.getByRole("dialog", { name: "Persons added" }).getByRole("link", { name: "Open cohort" }).click();
  await expect(heading(page, "Hand-picked")).toBeVisible();
  await expect.poll(async () => (await ask(data, "GET", `cohorts/${cohort.id}/`)).count, { timeout: 30_000 }).toBe(2);
  await expect(page.getByRole("button", { name: "Shopper 4", exact: true })).toBeVisible({ timeout: 15_000 });
});

test("a member sees the project and cannot change who may do what", async ({ page, data, browser, baseURL, watch, shot }) => {
  test.setTimeout(90_000);
  await data.shop(4);
  const id = Number((await data.sql("SELECT nextval('test_ids');")).trim());
  await data.sql(`INSERT INTO users (id, email, name, password_hash, email_verified_at, last_organization_id, last_team_id)
    SELECT ${id}, 'member-${id}@example.test', 'Plain Member', password_hash, now(), last_organization_id, last_team_id FROM users WHERE id = ${data.accounts.userId};
    INSERT INTO organization_members (organization_id, user_id, level) SELECT last_organization_id, ${id}, 1 FROM users WHERE id = ${data.accounts.userId};`);
  const context = await browser.newContext({ baseURL });
  await context.addCookies([{ name: "session", value: await seedSession({ sql: data.sql }, id), url: baseURL ?? "", httpOnly: true, sameSite: "Lax" }]);
  const other = await context.newPage();
  watch(other);
  const project = `/project/${data.team.id}`;
  for (const path of ["home", "insights", "dashboard", "feature_flags", "persons", "settings/project", "settings/members", "settings/organization", "settings/danger-zone", "settings/organization-danger-zone", "settings/organization-security", "settings/access-control", "settings/activity", "settings/server-keys", "settings/api-keys", "instance"]) {
    await other.goto(`${project}/${path}`);
    await expect(other.getByRole("heading", { level: 1 }).first(), path).toBeVisible();
    await other.waitForLoadState("networkidle", { timeout: 5000 }).catch(() => undefined);
    await expect(other.getByText(/went wrong/i), path).toHaveCount(0);
  }
  await other.goto(`${project}/settings/danger-zone`);
  await expect(other.getByRole("button", { name: "Delete project" })).toBeDisabled();
  await shot("member-danger-zone", { page: other });
  await other.goto(`${project}/settings/members`);
  await expect(other.getByText("Plain Member").first()).toBeVisible();
  await expect(other.getByRole("button", { name: "Actions for Test User" })).toHaveCount(0);
  // The work itself is open to members.
  await other.goto(`${project}/feature_flags/new`);
  await other.getByLabel("Flag key", { exact: true }).fill("by-a-member");
  await other.getByRole("button", { name: "Save", exact: true }).click();
  await expect(other).toHaveURL(/feature_flags\/\d+$/);
  // The server says no as well.
  const origin = new URL(baseURL ?? "").origin;
  const refused = await context.request.delete(`/api/projects/${data.team.id}/`, { headers: { origin } });
  expect(refused.status()).toBe(403);
  await page.goto(`${project}/feature_flags`);
  await expect(page.getByRole("link", { name: "by-a-member" })).toBeVisible();
  await context.close();
});

test("an app connects, reads, and is sent away again", async ({ page, data, playwright, baseURL, shot }) => {
  test.setTimeout(60_000);
  const back = "https://app.example.test/back";
  // Nobody listens there, so the browser stops where the answer would arrive.
  let answer: URL | undefined;
  await page.route(`${back}**`, (route) => {
    answer = new URL(route.request().url());
    return route.fulfill({ contentType: "text/html", body: "<h1>Back in the app</h1>" });
  });
  const app = await playwright.request.newContext({ baseURL });
  const registered = await app.post("/oauth/register", { data: { client_name: "Helper", redirect_uris: [back] } });
  expect(registered.status(), await registered.text()).toBe(201);
  const { client_id } = (await registered.json()) as { client_id: string };
  const verifier = randomBytes(32).toString("base64url");
  const request = new URLSearchParams({
    client_id, redirect_uri: back, response_type: "code", code_challenge: createHash("sha256").update(verifier).digest("base64url"), code_challenge_method: "S256",
    scope: "insight:read insight:write dashboard:read", state: randomUUID(),
  });
  await page.goto(`/oauth/authorize?${request.toString()}`);
  await expect(heading(page, "Connect Helper?")).toBeVisible();
  await expect(page.getByText(back)).toBeVisible();
  await expect(page.getByText(/Nobody has checked this/)).toBeVisible();
  await shot("oauth-consent");
  await page.getByRole("button", { name: "Allow" }).click();
  await expect(page.getByRole("heading", { name: "Back in the app" })).toBeVisible();
  expect(answer?.searchParams.get("state")).toBe(request.get("state"));
  const token = await app.post("/oauth/token", { form: { grant_type: "authorization_code", code: answer?.searchParams.get("code") ?? "", redirect_uri: back, client_id, code_verifier: verifier } });
  expect(token.status(), await token.text()).toBe(200);
  const { access_token } = (await token.json()) as { access_token: string };
  const headers = { authorization: `Bearer ${access_token}` };
  const insights = `/api/projects/${data.team.id}/insights/`;
  expect((await app.get(insights, { headers })).status()).toBe(200);
  // Only reading was chosen, and nothing about flags.
  expect((await app.post(insights, { headers, data: { name: "x" } })).status()).toBe(403);
  expect((await app.get(`/api/projects/${data.team.id}/feature_flags/`, { headers })).status()).toBe(403);

  await page.goto(`/project/${data.team.id}/settings/connected-apps`);
  await expect(page.getByRole("table", { name: "Connected apps" }).getByText("Helper").first()).toBeVisible();
  await shot("connected-apps");
  await page.getByRole("button", { name: "Revoke Helper" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Revoke access" }).click();
  await expect(page.getByText("No apps yet")).toBeVisible();
  expect((await app.get(insights, { headers })).status()).toBe(401);
  await app.dispose();
});
