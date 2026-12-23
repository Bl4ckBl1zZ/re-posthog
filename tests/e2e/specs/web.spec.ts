// What people do in the web app, with the real answers of the server: paths, errors, the
// content policy. The tests in web/e2e show the same pages on a fake one, with more cases.
import { createHmac } from "node:crypto";
import type { Page } from "@playwright/test";
import { expect, test as base } from "../fixtures.ts";

const heading = (page: Page, name: string) => page.getByRole("heading", { level: 1, name });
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

/** Fails for errors in the console, which include the content policy, and for answers that no test expects. */
const test = base.extend<{ expected: Set<number>; watch: (page: Page) => void }>({
  // eslint-disable-next-line no-empty-pattern
  expected: async ({}, use) => use(new Set()),
  watch: [
    async ({ page, expected }, use) => {
      const problems: string[] = [];
      const watch = (page: Page) => {
        page.on("pageerror", (error) => problems.push(String(error)));
        page.on("console", (message) => {
          if (message.type() === "error" && !message.text().startsWith("Failed to load resource")) problems.push(message.text());
        });
        page.on("response", (answer) => {
          const { pathname } = new URL(answer.url());
          if (answer.status() >= 400 && !expected.has(answer.status())) {
            problems.push(`${answer.status()} ${answer.request().method()} ${pathname}`);
          }
        });
      };
      watch(page);
      await use(watch);
      expect(problems).toEqual([]);
    },
    { auto: true },
  ],
});

test.beforeEach(({ context, baseURL }) => context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: baseURL }));

test("a new project shows how to install it until events arrive", async ({ page, data, shot, playwright, baseURL }) => {
  await page.goto(`/project/${data.team.id}`);
  await page.getByRole("button", { name: /Change project/ }).click();
  await page.getByRole("option", { name: "New project" }).click();
  await page.getByLabel("Name").fill("Mobile app");
  await page.getByRole("button", { name: "Create project" }).click();
  await expect(heading(page, "Install and token")).toBeVisible();
  await expect(page.getByText("Waiting for the first event")).toBeVisible();
  await page.getByRole("button", { name: "Copy token" }).click();
  const token = await page.evaluate(() => navigator.clipboard.readText());
  expect(token).toMatch(/^phc_/);
  await shot("web-install");
  const sdk = await playwright.request.newContext({ baseURL });
  expect((await sdk.post("/capture/", { data: { api_key: token, event: "hello", distinct_id: "ann" } })).status()).toBe(200);
  await sdk.dispose();
  await expect(page.getByText("Receiving events")).toBeVisible({ timeout: 20_000 });
  const id = new URL(page.url()).pathname.split("/")[2];
  await page.goto(`/project/${id}`);
  await expect(heading(page, "Install and token")).toHaveCount(0);
});

test("project settings are saved, and say what is wrong", async ({ page, data, expected, shot }) => {
  const settings = `/project/${data.team.id}/settings/project`;
  await page.goto(settings);
  await page.getByLabel("Name").fill("Corner shop");
  await page.getByRole("button", { name: "Rename project" }).click();
  await expect(page.getByText("Project name saved")).toBeVisible();
  await page.getByRole("combobox", { name: "Time zone" }).click();
  await page.keyboard.type("new york");
  await page.getByRole("option", { name: "America/New York" }).click();
  expected.add(400);
  await page.getByLabel("Web addresses of your app").fill("not an address");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByLabel("Web addresses of your app")).toHaveAttribute("aria-invalid", "true");
  await shot("web-project-error");
  expected.clear();
  await page.getByLabel("Web addresses of your app").fill("https://shop.example.test");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByText("Project settings saved")).toBeVisible();
  await page.reload();
  await expect(page.getByLabel("Name")).toHaveValue("Corner shop");
  await expect(page.getByRole("combobox", { name: "Time zone" })).toHaveText("America/New York");
  await expect(page.getByLabel("Web addresses of your app")).toHaveValue("https://shop.example.test");
});

test("the token can be replaced, and a project deleted", async ({ page, data }) => {
  await page.goto(`/project/${data.team.id}/settings/install`);
  await page.getByRole("button", { name: "Replace token" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Replace token" }).click();
  await expect(page.getByText("The project has a new token")).toBeVisible();
  await expect(page.getByText(data.team.token)).toHaveCount(0);
  await page.goto(`/project/${data.team.id}/settings/project`);
  await page.getByRole("button", { name: "Delete project" }).click();
  await page.getByRole("alertdialog").getByRole("textbox").fill("Shop");
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete project" }).click();
  // It was the only one.
  await expect(heading(page, "New project")).toBeVisible();
});

test("keys for people and for servers", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/settings/api-keys`);
  await page.getByRole("button", { name: "New key" }).first().click();
  await page.getByLabel("Name").fill("Reports");
  await page.getByRole("combobox", { name: "Access", exact: true }).click();
  await page.getByRole("option", { name: /Limited/ }).click();
  await page.getByRole("combobox", { name: "Access to Cohorts" }).click();
  await page.getByRole("option", { name: "Read", exact: true }).click();
  await page.getByRole("button", { name: "Create key" }).click();
  await expect(page.getByText(/^phx_\w{20}/)).toBeVisible();
  await page.getByRole("button", { name: "I have copied it" }).click();
  await expect(page.getByRole("cell", { name: "Cohorts (read)", exact: true })).toBeVisible();
  await shot("web-api-keys");
  await page.goto(`/project/${data.team.id}/settings/server-keys`);
  await page.getByRole("button", { name: "New key" }).first().click();
  await page.getByLabel("Name").fill("Backend");
  await page.getByRole("button", { name: "Create key" }).click();
  await expect(page.getByText(/^phs_\w{20}/)).toBeVisible();
  await page.getByRole("button", { name: "I have copied it" }).click();
  await page.getByRole("button", { name: "Delete Backend" }).click();
  await page.getByRole("button", { name: "Delete key" }).click();
  await expect(page.getByRole("cell", { name: "Backend", exact: true })).toHaveCount(0);
});

test("an invited person joins, and gets a new password", async ({ page, data, browser, baseURL, watch, expected, shot }) => {
  // Visitors are asked who they are.
  expected.add(401);
  const members = `/project/${data.team.id}/settings/members`;
  const email = `lee-${data.team.id}@example.test`;
  await page.goto(members);
  await page.getByRole("button", { name: "Invite someone" }).click();
  await page.getByRole("textbox", { name: "E-mail" }).fill(email);
  await page.getByRole("button", { name: "Create invite" }).click();
  const link = (await page.getByText(/\/signup\//).textContent())?.match(/https?:\S+/)?.[0] ?? "";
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
  await page.getByRole("button", { name: "New password for Lee" }).click();
  await page.getByRole("button", { name: "Make link" }).click();
  const reset = (await page.getByText(/\/reset\//).textContent())?.match(/https?:\S+/)?.[0] ?? "";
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

  await page.getByRole("button", { name: "Remove Lee" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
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
  await page.getByLabel("Name").fill("Robyn");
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
  await expect(page.getByText("This one")).toBeVisible();
});

test("the organisation is renamed", async ({ page, data }) => {
  await page.goto(`/project/${data.team.id}/settings/organization`);
  await page.getByLabel("Name").fill("Northwind Ltd");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByText("Organisation settings saved")).toBeVisible();
});

test("when the session ends, signing in again goes on with the page", async ({ page, data, context, expected }) => {
  await page.goto(`/project/${data.team.id}/settings/account`);
  await page.getByLabel("Name").fill("Kept");
  await context.clearCookies();
  expected.add(401).add(403);
  await page.getByRole("button", { name: "Save changes" }).click();
  const dialog = page.getByRole("dialog", { name: "Sign in again" });
  await dialog.getByLabel("Password", { exact: true }).fill(data.accounts.password);
  await dialog.getByRole("button", { name: "Sign in" }).click();
  await expect(dialog).toHaveCount(0);
  const name = page.getByRole("textbox", { name: "Name" });
  await expect(name).toHaveValue("Kept");
  // The request that found the session ended goes out again by itself.
  await expect(page.getByText("Your name was saved")).toBeVisible();
});

test("the live view takes up events again after a pause", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/activity/live`);
  await expect(page.getByText("Live", { exact: true })).toBeVisible();
  await data.capture([{ event: "order placed", distinct_id: "ann" }]);
  await expect(page.getByRole("button", { name: "order placed" }).first()).toBeVisible();
  await page.context().setOffline(true);
  await pause(500);
  await page.context().setOffline(false);
  await expect(page.getByText("Live", { exact: true })).toBeVisible({ timeout: 20_000 });
  await data.capture([{ event: "order paid", distinct_id: "ann" }]);
  await expect(page.getByRole("button", { name: "order paid" }).first()).toBeVisible();
  await shot("web-live");
});

test("a person with everything that is linked", async ({ page, data, shot }) => {
  await data.capture([
    { event: "order placed", distinct_id: "ann", properties: { $set: { email: "ann@example.test", plan: "pro" } } },
  ]);
  await page.goto(`/project/${data.team.id}/persons`);
  await page.getByRole("link", { name: "ann@example.test" }).click();
  await expect(heading(page, "ann@example.test")).toBeVisible();
  await shot("web-person");
  const tabs = page.getByRole("tab");
  await expect(tabs.first()).toBeVisible();
  for (const tab of await tabs.all()) {
    await tab.click();
    await expect(page.getByRole("tabpanel")).toBeVisible();
    await expect(page.getByText(/went wrong|not found/i)).toHaveCount(0);
    await page.waitForLoadState("networkidle");
  }
});
