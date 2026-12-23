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
  await page.getByRole("button", { name: "New feature" }).click();
  const dialog = page.getByRole("dialog", { name: "New early access feature" });
  await dialog.getByLabel("Name", { exact: true }).fill("Dark mode");
  await dialog.getByLabel("Description").fill("Easier on the eyes.");
  await dialog.getByLabel("Stage").click();
  await page.getByRole("option", { name: /^Beta/ }).click();
  await dialog.getByRole("button", { name: "Create feature" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("table", { name: "Early access features" }).getByRole("link", { name: "dark-mode", exact: true })).toBeVisible();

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

  await page.getByRole("link", { name: "Dark mode", exact: true }).click();
  const panel = page.getByRole("dialog", { name: "Dark mode" });
  await panel.getByLabel("Stage").click();
  await page.getByRole("option", { name: /^Released/ }).click();
  await panel.getByRole("checkbox", { name: /Release it to everybody/ }).check();
  await shot("early-access");
  await panel.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("Feature saved")).toBeVisible();
  await expect.poll(() => has("bob"), SOON).toBe(true);
  await expect.poll(() => features(bob), SOON).toEqual([]);
  await Promise.all(contexts.map((context) => context.close()));
  app.closeAllConnections();
  app.close();
});
