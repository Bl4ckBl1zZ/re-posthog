// Accounts, settings and the live view on the real server. The tests in web/e2e show the
// same pages on a fake one, with more cases.
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

const heading = (page: Page, name: string) => page.getByRole("heading", { level: 1, name });

/** Errors of the page itself. Chrome also logs answers such as 401, which tests expect. */
function errorsOf(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => {
    if (message.type() === "error" && !message.text().startsWith("Failed to load resource")) errors.push(message.text());
  });
  return errors;
}

test("every page in the menu opens", async ({ page, data }) => {
  // More than twenty pages, one after the other. Each has its own limit.
  test.setTimeout(90_000);
  await data.shop(8);
  const errors = errorsOf(page);
  const failed: string[] = [];
  page.on("response", (answer) => {
    if (answer.status() >= 400) failed.push(`${answer.status()} ${new URL(answer.url()).pathname}`);
  });
  await page.goto("/");
  const menu = page.getByRole("navigation").first();
  await expect(menu.getByRole("link").first()).toBeVisible();
  const links = await menu.getByRole("link").evaluateAll((all) => all.map((one) => one.getAttribute("href") ?? ""));
  expect(links.length).toBeGreaterThan(5);
  for (const link of new Set(links)) {
    await page.goto(link);
    await expect(page.getByRole("heading", { level: 1 }).first(), link).toBeVisible();
    await expect(page.getByRole("heading", { name: /went wrong|not found/i }), link).toHaveCount(0);
  }
  expect(errors).toEqual([]);
  expect(failed).toEqual([]);
});

test("new events show in the live view", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/activity/live`);
  await expect(page.getByRole("status").getByText("Live", { exact: true })).toBeVisible();
  await data.capture([{ event: "order placed", distinct_id: "ann", properties: { total: 42 } }]);
  await page.getByRole("button", { name: "order placed" }).first().click();
  await expect(page.getByRole("region", { name: "Details of order placed" })).toContainText('"total": 42');
  await shot("live");
});

test("a key made in the settings works until it is deleted", async ({ page, data, playwright, baseURL }) => {
  await page.goto(`/project/${data.team.id}/settings/api-keys`);
  await page.getByRole("button", { name: "Create personal API key" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Label").fill("Script");
  // A new key can do nothing until somebody chooses it.
  await dialog.getByRole("combobox", { name: "Preset" }).click();
  await page.getByRole("option", { name: "All access" }).click();
  await dialog.getByRole("button", { name: "Create key" }).click();
  const key = (await page.getByRole("dialog").getByText(/phx_\w+/).first().textContent())?.match(/phx_\w+/)?.[0];
  expect(key).toBeTruthy();
  // Without the cookies of the page.
  const script = await playwright.request.newContext({ baseURL, extraHTTPHeaders: { authorization: `Bearer ${key}` } });
  expect((await script.get("/api/users/@me/")).status()).toBeLessThan(404);
  await page.getByRole("button", { name: "I have copied it" }).click();
  await page.reload();
  await page.getByRole("button", { name: "Actions for Script" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("dialog").or(page.getByRole("alertdialog")).getByRole("button", { name: /delete/i }).click();
  await expect(page.getByRole("button", { name: "Script", exact: true })).toHaveCount(0);
  expect((await script.get("/api/users/@me/")).status()).toBe(401);
  await script.dispose();
});

test("settings are kept", async ({ page, data }) => {
  await page.goto(`/project/${data.team.id}/settings/project`);
  const name = page.getByLabel("Name", { exact: true });
  await expect(name).toHaveValue("Shop");
  await name.fill("Corner shop");
  await page.getByRole("button", { name: "Rename project" }).click();
  await expect(page.getByRole("button", { name: /Corner shop/ }).first()).toBeVisible();
  await page.reload();
  await expect(name).toHaveValue("Corner shop");
});

test("other people's projects stay closed", async ({ page, data }) => {
  // The project of the first test that ran, or of the set-up.
  const other = (await data.sql(`SELECT min(id) FROM teams WHERE id <> ${data.team.id};`)).trim();
  await page.goto(`/project/${other}/activity/live`);
  await expect(page.getByRole("status").getByText("Live", { exact: true })).toHaveCount(0);
  const answer = await page.request.get(`/api/projects/${other}/persons/`);
  expect([403, 404]).toContain(answer.status());
});

test.describe("visitors", () => {
  test.use({ signedIn: false });

  test("sign in, come back to the page, and sign out", async ({ page, data }) => {
    await page.goto(`/project/${data.team.id}/persons`);
    await expect(heading(page, "Sign in")).toBeVisible();
    await page.getByLabel("E-mail").fill(data.accounts.email);
    await page.getByLabel("Password", { exact: true }).fill("wrong password");
    await page.getByRole("button", { name: "Sign in" }).click();
    await expect(page.getByRole("alert")).toHaveText(/^Invalid e-?mail or password\.$/);
    await page.getByLabel("Password", { exact: true }).fill(data.accounts.password);
    await page.getByRole("button", { name: "Sign in" }).click();
    await expect(heading(page, "Persons")).toBeVisible();
    expect((await page.request.get(`/api/projects/${data.team.id}/persons/`)).status()).toBe(200);
    await page.context().clearCookies();
    await page.reload();
    await expect(heading(page, "Sign in")).toBeVisible();
  });
});
