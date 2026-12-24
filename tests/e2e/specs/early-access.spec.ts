// Early access as people of an app see it: the real posthog-js, loaded from the server, lists
// what they can join, and who joins gets it.
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test } from "../fixtures.ts";

/** Changes show within seconds, but not at once. */
const SOON = { timeout: 20_000 };

test("people join a feature, leave it, and get it when it is released", async ({ page, data, browser, baseURL, shot }) => {
  test.setTimeout(120_000);
  const app = createServer((_, response) => {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    response.end(`<!doctype html><html><head><title>Shop</title><script src="${baseURL}/static/array.js" crossorigin="anonymous"></script>
      <script>posthog.init(${JSON.stringify(data.team.token)}, {api_host: ${JSON.stringify(baseURL)}, opt_out_useragent_filter: true, loaded: () => { window.loaded = true }})</script>
      </head><body><h1>Shop</h1></body></html>`);
  });
  await new Promise<void>((resolve) => app.listen(0, "127.0.0.1", resolve));
  const site = `http://127.0.0.1:${(app.address() as AddressInfo).port}`;
  const contexts = [await browser.newContext(), await browser.newContext()];
  const enter = async (context: (typeof contexts)[number], id: string) => {
    const visitor = await context.newPage();
    await visitor.goto(site);
    await visitor.waitForFunction("window.loaded === true");
    await visitor.evaluate((id) => (window as any).posthog.identify(id), id);
    return visitor;
  };
  type Visitor = Awaited<ReturnType<typeof enter>>;
  const features = (visitor: Visitor): Promise<{ name: string; flagKey: string; stage: string }[]> =>
    visitor.evaluate(() => new Promise((resolve) => (window as any).posthog.getEarlyAccessFeatures(resolve, true, ["beta"])));
  const join = (visitor: Visitor, yes: boolean) =>
    visitor.evaluate((yes) => (window as any).posthog.updateEarlyAccessFeatureEnrollment("dark-mode", yes), yes);
  /** What the server says, not what the SDK remembers. */
  const has = async (id: string) => {
    const answer = await page.request.post("/flags/?v=2", { data: { token: data.team.token, distinct_id: id } });
    return (await answer.json()).flags["dark-mode"]?.enabled ?? false;
  };

  await page.goto(`/project/${data.team.id}/early_access_features`);
  await page.getByRole("link", { name: "New feature" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Dark mode");
  await page.getByLabel("Description").fill("Easier on the eyes.");
  await page.getByRole("button", { name: "Save as draft" }).click();
  await expect(page.getByRole("link", { name: "dark-mode", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Release" }).click();
  await page.getByRole("menuitem", { name: /^Beta/ }).click();
  await expect(page.getByText(/enabled for wider testing/)).toBeVisible();

  const [ann, bob] = [await enter(contexts[0], "ann"), await enter(contexts[1], "bob")];
  await expect.poll(() => features(ann), SOON).toMatchObject([{ name: "Dark mode", flagKey: "dark-mode", stage: "beta" }]);
  expect(await has("ann")).toBe(false);
  await join(ann, true);
  await expect.poll(() => has("ann"), SOON).toBe(true);
  // Also in the app itself, after a new visit.
  await ann.reload();
  await expect.poll(() => ann.evaluate(() => (window as any).posthog.isFeatureEnabled("dark-mode")), SOON).toBe(true);
  expect(await has("bob")).toBe(false);
  await join(ann, false);
  await expect.poll(() => has("ann"), SOON).toBe(false);

  // The choice is a property of the person, which is stored a moment after the event.
  await expect(async () => {
    await page.reload();
    await expect(page.getByRole("tab", { name: "Opted-Out Users (1)" })).toBeVisible({ timeout: 2000 });
  }).toPass(SOON);
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByRole("combobox", { name: "Stage of the feature" }).click();
  await page.getByRole("option", { name: "General availability" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const question = page.getByRole("dialog", { name: "Promote to general availability?" });
  await question.getByRole("checkbox", { name: /Roll out to all users/ }).check();
  await shot("early-access");
  await question.getByRole("button", { name: "Promote to GA" }).click();
  await expect(page.getByText(/can no longer be edited/)).toBeVisible();
  await expect.poll(() => has("bob"), SOON).toBe(true);
  await expect.poll(() => features(bob), SOON).toEqual([]);
  await Promise.all(contexts.map((context) => context.close()));
  app.closeAllConnections();
  app.close();
});
