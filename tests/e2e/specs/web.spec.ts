// What people do in the web app, with the real answers of the server: paths, errors, the
// content policy. The tests in web/e2e show the same pages on a fake one, with more cases.
import { createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { seedSession } from "../../../tools/test/lib/seed.ts";
import { expect, test } from "../watched.ts";

const heading = (page: Page, name: string) => page.getByRole("heading", { level: 1, name });
/** The menu at the top left, with the entries of the project or organisation whose name is given. */
async function openPlaces(page: Page, name: string) {
  await page.getByRole("button", { name: /Change project/ }).click();
  await page.getByRole("menuitem", { name }).first().click();
}
/** The first steps of a new project, up to how to install it. */
async function startProject(page: Page) {
  await expect(heading(page, "Which products would you like to use?")).toBeVisible();
  await page.getByRole("button", { name: /^Product analytics/ }).click();
  await page.getByRole("button", { name: "Get started" }).click();
  await expect(heading(page, "Install")).toBeVisible();
}
const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** What an app on a phone shows for the secret. */
function code(secret: string, step = Math.floor(Date.now() / 30_000)) {
  const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  const bits = [...secret.replace(/[\s=]/g, "")].map((letter) => letters.indexOf(letter).toString(2).padStart(5, "0")).join("");
  const key = Buffer.from((bits.match(/.{8}/g) ?? []).map((byte) => Number.parseInt(byte, 2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const hash = createHmac("sha1", key).update(counter).digest();
  const at = hash[19] & 15;
  return String((hash.readUInt32BE(at) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}

test.beforeEach(({ context, baseURL }) => context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: baseURL }));

test("a new project shows how to install it until events arrive", async ({ page, data, shot, playwright, baseURL }) => {
  await page.goto(`/project/${data.team.id}`);
  await openPlaces(page, "Shop");
  await page.getByRole("menuitem", { name: "New project" }).click();
  await page.getByRole("dialog").getByLabel("Name").fill("Mobile app");
  await page.getByRole("button", { name: "Create project" }).click();
  await startProject(page);
  await expect(page.getByText("Waiting for the first event")).toBeVisible();
  const token = (await page.getByText(/phc_\w{20}/).first().textContent())?.match(/phc_\w+/)?.[0];
  expect(token).not.toBe(data.team.token);
  await shot("web-install");
  const sdk = await playwright.request.newContext({ baseURL });
  expect((await sdk.post("/capture/", { data: { api_key: token, event: "hello", distinct_id: "ann" } })).status()).toBe(200);
  await sdk.dispose();
  await expect(page.getByText("Receiving events")).toBeVisible({ timeout: 20_000 });
  const id = new URL(page.url()).pathname.split("/")[2];
  await page.goto(`/project/${id}/settings/install`);
  await expect(page.getByText("Receiving events")).toBeVisible();
  await page.getByRole("button", { name: "Copy token" }).click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(token);
});

test("project settings are saved, and say what is wrong", async ({ page, data, shot }) => {
  const settings = `/project/${data.team.id}/settings/project`;
  await page.goto(settings);
  await page.getByLabel("Name", { exact: true }).fill("Corner shop");
  await page.getByRole("button", { name: "Rename project" }).click();
  await expect(page.getByText("Project name saved")).toBeVisible();
  await page.getByRole("combobox", { name: "Time zone" }).click();
  await page.keyboard.type("new york");
  await page.getByRole("option", { name: "America/New York" }).click();
  // Past events move to other days, so it asks.
  await page.getByRole("button", { name: "Change time zone" }).click();
  await expect(page.getByText("Project settings saved")).toBeVisible();
  const web = `/project/${data.team.id}/settings/web-analytics`;
  await page.goto(web);
  await page.getByRole("button", { name: "Add authorized URL" }).click();
  await page.getByRole("textbox", { name: "Web address" }).fill("not an address");
  const save = page.locator("form").filter({ has: page.getByRole("textbox", { name: "Web address" }) }).getByRole("button", { name: "Save", exact: true });
  await expect(save).toBeDisabled();
  await shot("web-project-error");
  await page.getByRole("textbox", { name: "Web address" }).fill("https://shop.example.test");
  await save.click();
  await expect(page.getByText("Project settings saved")).toBeVisible();
  await page.reload();
  await expect(page.getByRole("list", { name: "Web addresses of your app" })).toContainText("https://shop.example.test");
  await page.goto(settings);
  await expect(page.getByLabel("Name", { exact: true })).toHaveValue("Corner shop");
  await expect(page.getByRole("combobox", { name: "Time zone" })).toHaveText("America/New York");
});

test("the token can be replaced, and a project deleted", async ({ page, data }) => {
  await page.goto(`/project/${data.team.id}/settings/install`);
  await expect(page.getByText(data.team.token).first()).toBeVisible();
  await page.getByRole("button", { name: "Reset project token" }).click();
  await page.getByRole("alertdialog").getByRole("textbox").fill("RESET");
  await page.getByRole("alertdialog").getByRole("button", { name: "Reset", exact: true }).click();
  await expect(page.getByText("The project has a new token")).toBeVisible();
  await expect(page.getByText(data.team.token)).toHaveCount(0);
  await page.goto(`/project/${data.team.id}/settings/danger-zone`);
  await page.getByRole("button", { name: "Delete project" }).click();
  await page.getByRole("alertdialog").getByRole("textbox").fill("Shop");
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete project" }).click();
  // It was the only one.
  await expect(heading(page, "New project")).toBeVisible();
});

test("keys for people and for servers", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/settings/api-keys`);
  await page.getByRole("button", { name: "Create personal API key" }).first().click();
  await page.getByRole("dialog").getByLabel("Label").fill("Reports");
  await page.getByRole("searchbox", { name: "Search scopes" }).fill("cohorts");
  await page.getByRole("radiogroup", { name: "Access to Cohorts" }).getByRole("radio", { name: "Read" }).click();
  await page.getByRole("button", { name: "Create key" }).click();
  await expect(page.getByText(/^phx_\w{20}/)).toBeVisible();
  await page.getByRole("button", { name: "I have copied it" }).click();
  await expect(page.getByRole("row", { name: /Reports/ })).toContainText("cohort:read");
  await shot("web-api-keys");
  await page.goto(`/project/${data.team.id}/settings/server-keys`);
  await page.getByRole("button", { name: "Create project secret API key" }).first().click();
  await page.getByRole("dialog").getByLabel("Label").fill("Backend");
  await page.getByRole("combobox", { name: "Preset" }).click();
  await page.getByRole("option", { name: "Local feature flag evaluation" }).click();
  await page.getByRole("combobox", { name: "Expiration" }).click();
  await page.getByRole("option", { name: "30 days" }).click();
  await page.getByRole("button", { name: "Create key" }).click();
  const value = page.getByText(/^phs_\w{20}/);
  await expect(value).toBeVisible();
  const first = await value.textContent();
  await page.getByRole("button", { name: "I have copied it" }).click();
  const row = page.getByRole("row", { name: /Backend/ });
  const ends = async () => (await data.sql(`SELECT round(extract(epoch FROM expires_at - now()) / 86400) FROM team_secret_keys WHERE team_id = ${data.team.id};`)).trim();
  expect(await ends()).toBe("30");
  await expect(row.getByText("Active")).toBeVisible();
  const works = async (key: string | null) => (await fetch(`${data.api.url}/api/feature_flag/local_evaluation/?token=${data.team.token}`, { headers: { authorization: `Bearer ${key}` } })).status;
  expect(await works(first)).toBe(200);

  // A new value, that ends at another time.
  await page.getByRole("button", { name: "Actions for Backend" }).click();
  await page.getByRole("menuitem", { name: "Roll" }).click();
  await page.getByRole("combobox", { name: "New key expires" }).click();
  await page.getByRole("option", { name: "7 days" }).click();
  await page.getByRole("button", { name: "Roll", exact: true }).click();
  await expect(value).toBeVisible();
  const second = await value.textContent();
  await page.getByRole("button", { name: "I have copied it" }).click();
  expect(await ends()).toBe("7");
  expect([await works(first), await works(second)]).toEqual([401, 200]);

  // Its time is over: it does nothing any more, and the page says so.
  await data.sql(`UPDATE team_secret_keys SET expires_at = now() - interval '1 minute' WHERE team_id = ${data.team.id};`);
  await expect.poll(() => works(second), { timeout: 30_000 }).toBe(401);
  await page.reload();
  await expect(row.getByText("Expired")).toBeVisible();
  await shot("web-server-keys");
  await page.getByRole("button", { name: "Actions for Backend" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Delete key" }).click();
  await expect(page.getByRole("button", { name: "Backend", exact: true })).toHaveCount(0);
});

test("an invited person joins, and gets a new password", async ({ page, data, browser, baseURL, watch, expected, shot }) => {
  // Visitors are asked who they are.
  expected.add(401);
  const members = `/project/${data.team.id}/settings/members`;
  const email = `lee-${data.team.id}@example.test`;
  await page.goto(members);
  await page.getByRole("button", { name: "Invite team member" }).click();
  await page.getByRole("textbox", { name: "E-mail address 1" }).fill(email);
  await page.getByRole("button", { name: "Invite 1 team member" }).click();
  const link = (await page.getByRole("dialog").getByText(/\/signup\//).first().textContent())?.match(/https?:\S+/)?.[0] ?? "";
  await page.getByRole("button", { name: "Done" }).click();

  const context = await browser.newContext({ baseURL });
  const other = await context.newPage();
  watch(other);
  await other.goto(link);
  await other.getByLabel("Your name").fill("Lee");
  await other.getByLabel("Password", { exact: true }).fill("a long enough password 7");
  await shot("web-invite", { page: other });
  await other.getByRole("button", { name: /Join|Create account/ }).click();
  await expect(other.getByRole("button", { name: /Change project/ })).toBeVisible();

  await page.reload();
  await expect(page.getByText(email)).toBeVisible();
  await shot("web-members");
  await page.getByRole("button", { name: "Actions for Lee" }).click();
  await page.getByRole("menuitem", { name: "Make a link for a new password" }).click();
  await page.getByRole("button", { name: "Make link" }).click();
  const reset = (await page.getByRole("dialog").getByText(/\/reset\//).first().textContent())?.match(/https?:\S+/)?.[0] ?? "";
  await page.getByRole("button", { name: "Done" }).click();
  await context.clearCookies();
  await other.goto(reset);
  await other.getByLabel("New password").fill("another long password 8");
  await other.getByRole("radio", { name: /Yes: stay/ }).click();
  await shot("web-reset", { page: other });
  await other.getByRole("button", { name: "Change password" }).click();
  await expect(other.getByRole("button", { name: "Change password" })).toHaveCount(0);
  await other.goto("/login");
  await other.getByLabel("E-mail").fill(email);
  await other.getByLabel("Password", { exact: true }).fill("another long password 8");
  await other.getByRole("button", { name: "Sign in" }).click();
  await expect(other.getByRole("button", { name: /Change project/ })).toBeVisible();
  await context.close();

  await page.getByRole("button", { name: "Actions for Lee" }).click();
  await page.getByRole("menuitem", { name: "Remove from organisation" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove", exact: true }).click();
  await expect(page.getByText(email)).toHaveCount(0);
});

test("a second factor from set-up to sign-in", async ({ page, data, context, expected, shot }) => {
  const confirm = async (action: string, password = data.accounts.password) => {
    await page.getByLabel("Your password").fill(password);
    await page.getByRole("button", { name: action }).click();
  };
  await page.goto(`/project/${data.team.id}/settings/security`);
  await page.getByRole("button", { name: "Set up second factor" }).click();
  expected.add(400);
  await confirm("Continue", "wrong");
  await expect(page.getByLabel("Your password")).toHaveAttribute("aria-invalid", "true");
  expected.clear();
  await confirm("Continue");
  await expect(page.getByRole("img", { name: /QR code/ })).toBeVisible();
  const text = (await page.getByRole("dialog").innerText()).replaceAll(" ", "");
  const secret = text.match(/[A-Z2-7]{26,}/)?.[0] ?? "";
  await page.getByLabel("Code from the app").fill(code(secret));
  await page.getByRole("button", { name: "Turn on" }).click();
  await page.getByRole("button", { name: "I have stored them" }).click();
  await expect(page.getByText("10 backup codes left.")).toBeVisible();
  await shot("web-security");

  await context.clearCookies();
  expected.add(401);
  await page.goto(`/project/${data.team.id}/settings/security`);
  await page.getByLabel("E-mail").fill(data.accounts.email);
  await page.getByLabel("Password", { exact: true }).fill(data.accounts.password);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(heading(page, "Enter your code")).toBeVisible();
  // Each code works once, so this needs the next one, which counts already.
  await page.getByLabel("Code").fill(code(secret, Math.floor(Date.now() / 30_000) + 1));
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("10 backup codes left.")).toBeVisible();
});

test("name, password and sessions of the account", async ({ page, data, expected }) => {
  await page.goto(`/project/${data.team.id}/settings/account`);
  await page.getByLabel("Name", { exact: true }).fill("Robyn");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByText("Your name was saved")).toBeVisible();
  expected.add(400);
  await page.getByLabel("Current password").fill("nope");
  await page.getByLabel("New password").fill("a new good password 9");
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(page.getByLabel("Current password")).toHaveAttribute("aria-invalid", "true");
  expected.clear();
  await page.getByLabel("Current password").fill(data.accounts.password);
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(page.getByText("Password changed")).toBeVisible();
  await page.goto(`/project/${data.team.id}/settings/security`);
  await expect(page.getByText("This device", { exact: true })).toBeVisible();
});

test("another organisation is apart from the first", async ({ page, data, playwright, browser, baseURL, watch, shot }) => {
  // Many pages after each other, and two waits for events.
  test.setTimeout(90_000);
  const { userId, teams } = data.accounts;
  await data.capture([{ event: "of the first", distinct_id: "ann" }]);
  await page.goto(`/project/${data.team.id}/activity/explore`);
  await openPlaces(page, "Shop");
  await expect(page.getByRole("menuitem", { name: "New environment" })).toBeVisible();
  await page.reload();
  // Only those who manage the server may.
  await openPlaces(page, "Test organisation");
  await expect(page.getByRole("menuitem", { name: "Test organisation" })).toHaveCount(2);
  await expect(page.getByRole("menuitem", { name: "New organisation" })).toHaveCount(0);
  await data.sql(`UPDATE users SET is_instance_admin = true WHERE id = ${userId};`);
  await page.reload();
  await openPlaces(page, "Test organisation");
  await page.getByRole("menuitem", { name: "New organisation" }).click();
  await page.getByLabel("Name of the organisation").fill("Bakery");
  await page.getByLabel("First project").fill("Bread");
  await shot("web-new-organisation");
  await page.getByRole("button", { name: "Create organisation" }).click();
  await startProject(page);
  await expect(page.getByRole("dialog", { name: "New organisation" })).toHaveCount(0);
  const id = Number(new URL(page.url()).pathname.split("/")[2]);
  expect(teams.map((team) => team.id)).not.toContain(id);
  const token = (await page.getByText(/phc_\w{20}/).first().textContent())?.match(/phc_\w+/)?.[0];
  const sdk = await playwright.request.newContext({ baseURL });
  expect((await sdk.post("/capture/", { data: { api_key: token, event: "of the second", distinct_id: "bob" } })).status()).toBe(200);
  await sdk.dispose();
  await expect(page.getByText("Receiving events")).toBeVisible({ timeout: 20_000 });

  // Each has its own events and persons, also for the owner of both.
  const names = async (team: number) => {
    const query = { kind: "HogQLQuery", query: "SELECT DISTINCT event FROM events ORDER BY event" };
    const answer = await page.request.post(`/api/environments/${team}/query/`, { data: { query }, headers: { origin: baseURL ?? "" } });
    return ((await answer.json()) as { results: string[][] }).results.flat();
  };
  await expect.poll(() => names(id)).toEqual(["of the second"]);
  expect(await names(data.team.id)).toEqual(["of the first"]);

  // Somebody else in the first one, who is an owner there and manages the server, sees nothing of it.
  const [colleague, organization] = (
    await data.sql(`WITH person AS (
        INSERT INTO users (email, name, password_hash, email_verified_at, is_instance_admin)
        SELECT 'colleague-' || id || '@example.test', 'Colleague', password_hash, now(), true FROM users WHERE id = ${userId}
        RETURNING id)
      INSERT INTO organization_members (organization_id, user_id, level)
      SELECT p.organization_id, person.id, 15 FROM person, teams t JOIN projects p ON p.id = t.project_id WHERE t.id = ${data.team.id}
      RETURNING user_id || ' ' || (SELECT p.organization_id FROM teams t JOIN projects p ON p.id = t.project_id WHERE t.id = ${id});`)
  ).trim().split("\n")[0].split(" ");
  const context = await browser.newContext({ baseURL });
  const value = await seedSession(data, Number(colleague));
  await context.addCookies([{ name: "session", value, url: baseURL ?? "", httpOnly: true, sameSite: "Lax" }]);
  const other = await context.newPage();
  watch(other);
  await other.goto(`/project/${data.team.id}`);
  await openPlaces(other, "Test organisation");
  await expect(other.getByRole("menuitem", { name: "New organisation" })).toBeVisible();
  await expect(other.getByRole("menuitem", { name: /Bakery|Bread/ })).toHaveCount(0);
  for (const path of [`environments/${id}/`, `projects/${id}/persons/`, `projects/${id}/insights/`, `organizations/${organization}/`, `organizations/${organization}/members/`]) {
    expect((await context.request.get(`/api/${path}`)).status(), path).toBe(404);
  }
  await context.close();

  // And back to the first.
  await openPlaces(page, "Bakery");
  await page.getByRole("menuitem", { name: "Test organisation" }).click();
  await expect(page).toHaveURL(new RegExp(`/project/${data.team.id}(/|$)`));
});

test("a second environment has its own token, and is deleted", async ({ page, data }) => {
  await page.goto(`/project/${data.team.id}/settings/project`);
  await page.getByRole("button", { name: "New environment" }).click();
  await page.getByRole("dialog").getByLabel("Name").fill("Staging");
  await page.getByRole("button", { name: "Create environment" }).click();
  await startProject(page);
  await expect(page.getByText(/phc_\w{20}/).first()).toBeVisible();
  await expect(page.getByText(data.team.token)).toHaveCount(0);
  await openPlaces(page, "Staging");
  // The first menu has the project of the same name.
  await page.getByRole("menu", { name: "Staging", exact: true }).getByRole("menuitem", { name: "Shop", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`/project/${data.team.id}(/|$)`));
  await page.goto(`/project/${data.team.id}/settings/project`);
  await page.getByRole("button", { name: "Delete Staging" }).click();
  await page.getByRole("alertdialog").getByRole("textbox").fill("Staging");
  await page.getByRole("alertdialog").getByRole("button", { name: /Delete/ }).click();
  await expect(page.getByText("Environment deleted")).toBeVisible();
  await expect(page.getByRole("button", { name: "Delete Staging" })).toHaveCount(0);
});

test("persons are called by the property that the project chose", async ({ page, data }) => {
  await data.capture([{ event: "seen", distinct_id: "c-1", properties: { $set: { email: "ann@example.test", company: "Bakery Ltd" } } }]);
  await page.goto(`/project/${data.team.id}/persons`);
  await expect(page.getByRole("button", { name: "ann@example.test", exact: true })).toBeVisible();
  await page.goto(`/project/${data.team.id}/settings/product-analytics`);
  const names = page.getByRole("combobox", { name: "Properties for the name" });
  for (const name of ["company", "email"]) {
    await names.fill(name);
    await page.getByRole("option", { name }).first().click();
  }
  await page.keyboard.press("Escape");
  await page.getByRole("region", { name: "Person display name" }).getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Project settings saved")).toBeVisible();
  // Every process sees the change within seconds.
  await expect(async () => {
    await page.goto(`/project/${data.team.id}/persons`);
    await expect(page.getByRole("button", { name: "Bakery Ltd", exact: true })).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 30_000 });
});

test("another e-mail address, and the end of an account", async ({ page, data, expected, browser, baseURL }) => {
  const { email, password, userId } = data.accounts;
  await page.goto(`/project/${data.team.id}/settings/account`);
  const change = async (address: string, own: string) => {
    await page.getByLabel("New e-mail address").fill(address);
    await page.getByLabel("Your password").fill(own);
    await page.getByRole("button", { name: "Change address" }).click();
  };
  await page.getByRole("button", { name: "Change e-mail address" }).click();
  expected.add(400);
  await change(`new-${email}`, "nope");
  await expect(page.getByLabel("Your password")).toHaveAttribute("aria-invalid", "true");
  await change(`new-${email}`, password);
  await expect(page.getByText("E-mail address changed")).toBeVisible();
  await expect(page.getByText(`new-${email}`)).toBeVisible();
  // The old address opens nothing any more.
  const context = await browser.newContext({ baseURL });
  const login = (address: string) =>
    context.request.post("/api/login/", { data: { email: address, password }, headers: { origin: baseURL ?? "" } });
  expect((await login(email)).status()).toBe(400);
  expect((await login(`new-${email}`)).status()).toBe(200);

  await page.goto(`/project/${data.team.id}/settings/account-danger-zone`);
  const remove = async () => {
    await page.getByRole("button", { name: "Delete account" }).click();
    await page.getByLabel("Your password").fill(password);
    await page.getByRole("button", { name: "Delete my account" }).click();
  };
  expected.add(409);
  await remove();
  await expect(page.getByText(/You are the only owner of Test organisation/)).toBeVisible();
  // Somebody else becomes one.
  await data.sql(`WITH person AS (INSERT INTO users (email, name) VALUES ('heir-${userId}@example.test', 'Heir') RETURNING id)
    INSERT INTO organization_members (organization_id, user_id, level)
    SELECT m.organization_id, person.id, 15 FROM person, organization_members m WHERE m.user_id = ${userId};`);
  await page.getByRole("button", { name: "Cancel" }).click();
  // Nobody is signed in then.
  expected.add(401);
  await remove();
  await expect(page).toHaveURL(/\/login/);
  expect((await login(`new-${email}`)).status()).toBe(400);
  expect((await data.sql(`SELECT count(*) FROM users WHERE id = ${userId};`)).trim()).toBe("0");
  await context.close();
});

test("the organisation is renamed", async ({ page, data }) => {
  await page.goto(`/project/${data.team.id}/settings/organization`);
  await page.getByLabel("Name", { exact: true }).fill("Northwind Ltd");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByText("Organisation settings saved")).toBeVisible();
});

test("when the session ends, signing in again goes on with the page", async ({ page, data, context, expected }) => {
  await page.goto(`/project/${data.team.id}/settings/account`);
  await page.getByLabel("Name", { exact: true }).fill("Kept");
  await context.clearCookies();
  expected.add(401).add(403);
  await page.getByRole("button", { name: "Save changes" }).click();
  const dialog = page.getByRole("dialog", { name: "Sign in again" });
  await dialog.getByLabel("Password", { exact: true }).fill(data.accounts.password);
  await dialog.getByRole("button", { name: "Sign in" }).click();
  await expect(dialog).toHaveCount(0);
  const name = page.getByRole("textbox", { name: "Name", exact: true });
  await expect(name).toHaveValue("Kept");
  // The request that found the session ended goes out again by itself.
  await expect(page.getByText("Your name was saved")).toBeVisible();
});

test("the live view takes up events again after a pause", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/activity/live`);
  await expect(page.getByRole("status").getByText("Live", { exact: true })).toBeVisible();
  await data.capture([{ event: "order placed", distinct_id: "ann" }]);
  await expect(page.getByRole("button", { name: "order placed" }).first()).toBeVisible();
  await page.context().setOffline(true);
  await pause(500);
  await page.context().setOffline(false);
  await expect(page.getByRole("status").getByText("Live", { exact: true })).toBeVisible({ timeout: 20_000 });
  await data.capture([{ event: "order paid", distinct_id: "ann" }]);
  await expect(page.getByRole("button", { name: "order paid" }).first()).toBeVisible();
  await shot("web-live");
});

test("a person with everything that is linked", async ({ page, data, shot }) => {
  await data.capture([
    { event: "order placed", distinct_id: "ann", properties: { $set: { email: "ann@example.test", plan: "pro" } } },
  ]);
  await page.goto(`/project/${data.team.id}/persons`);
  // The first click opens a card, and the second one the page.
  const ann = page.getByRole("button", { name: "ann@example.test", exact: true });
  await ann.click();
  await ann.click();
  await expect(heading(page, "ann@example.test")).toBeVisible();
  await shot("web-person");
  const tabs = page.getByRole("tab");
  await expect(tabs.first()).toBeVisible();
  for (const tab of await tabs.all()) {
    await tab.click();
    // The one before is still there for a moment, but inert.
    await expect(page.locator("[role=tabpanel]:not([inert])")).toBeVisible();
    await expect(page.getByText(/went wrong|not found/i)).toHaveCount(0);
    await page.waitForLoadState("networkidle");
  }
});

test("the activity log is saved as an Excel file, with the filters of the page", async ({ page, data }) => {
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  for (const key of ["new-checkout", "old-banner"]) {
    const made = await page.request.post(`/api/projects/${data.team.id}/feature_flags/`, { headers, data: { key, name: "Café & <bar>, \"quoted\"", filters: { groups: [{ properties: [], rollout_percentage: 100 }] } } });
    expect(made.status(), await made.text()).toBe(201);
  }
  await page.goto(`/project/${data.team.id}/settings/activity?scope=FeatureFlag`);
  await expect(page.getByText("old-banner").first()).toBeVisible();
  await page.getByRole("button", { name: "Export", exact: true }).click();
  const [saved] = await Promise.all([page.waitForEvent("download"), page.getByRole("menuitem", { name: "XLSX" }).click()]);
  expect(saved.suggestedFilename()).toMatch(/\.xlsx$/);
  const file = readFileSync(await saved.path());
  expect(file.subarray(0, 2).toString()).toBe("PK");
  // Our files are not compressed.
  const text = file.toString("utf8");
  expect(text).toContain("new-checkout");
  expect(text).toContain("old-banner");
});
