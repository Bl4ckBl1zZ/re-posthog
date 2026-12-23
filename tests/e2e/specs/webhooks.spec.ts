// What leaves the server: destinations and alerts, received here like by a customer.
import { randomUUID } from "node:crypto";
import { expect, test as base } from "../fixtures.ts";

interface Received {
  path: string;
  headers: Record<string, unknown>;
  body: string;
}

const test = base.extend<{ hook: { url: string; received(): Promise<Received[]> } }>({
  hook: async ({}, use) => {
    const url = `${process.env.E2E_RECEIVER}/${randomUUID()}`;
    await use({ url, received: async () => (await fetch(url)).json() });
  },
});

// What the server says about its attempts.
test.afterEach(async ({ page, data }, { status, expectedStatus }) => {
  if (status === expectedStatus) return;
  const get = async (path: string) => {
    const answer = await page.request.get(`/api/projects/${data.team.id}/${path}`, { headers: { authorization: `Bearer ${data.accounts.apiKey}` } });
    return answer.json().catch(() => ({ status: answer.status() }));
  };
  const print = (what: string, value: unknown) => console.log(`${what}: ${JSON.stringify(value).slice(0, 2000)}`);
  const destination = page.url().match(/destinations\/([\w-]{36})/)?.[1];
  if (destination) print("deliveries", await get(`destinations/${destination}/deliveries`));
  const alert = new URL(page.url()).searchParams.get("alert");
  if (alert) print("alert", (await get(`alerts/${alert}/`)).checks);
});

test("a destination sends each new event", async ({ page, data, hook, shot }) => {
  test.setTimeout(90_000);
  await page.goto(`/project/${data.team.id}/destinations/new`);
  await page.getByRole("link", { name: /Webhook/ }).click();
  await page.getByRole("textbox", { name: "Address" }).fill(`${hook.url}/events`);
  await page.getByRole("textbox", { name: /^Secret headers/ }).fill("Authorization: Bearer synthetic");
  await page.getByRole("button", { name: "Create destination" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Webhook" })).toBeVisible();

  // It may take a moment until the ingestion knows it.
  await expect(async () => {
    await data.capture([{ event: "order completed", distinct_id: "ann", properties: { total: 12 } }]);
    await expect.poll(async () => (await hook.received()).length, { timeout: 5000 }).toBeGreaterThan(0);
  }).toPass({ timeout: 40_000 });
  const { path, headers, body } = (await hook.received())[0];
  expect(path).toBe("/events");
  expect(headers.authorization).toBe("Bearer synthetic");
  expect(JSON.parse(body).event).toMatchObject({ event: "order completed", distinct_id: "ann", properties: { total: 12 } });
  await page.goto(`${page.url().split("?")[0]}?tab=deliveries`);
  await expect(page.getByRole("table", { name: "Deliveries" }).getByText("order completed").first()).toBeVisible();
  await shot("destination");
});

test("an alert fires and tells a webhook", async ({ page, data, hook, shot }) => {
  test.setTimeout(90_000);
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const api = `/api/projects/${data.team.id}`;
  const yesterday = new Date(Date.now() - 86_400_000);
  await data.capture(["ann", "bob", "eve"].map((distinct_id) => ({ event: "refund", distinct_id, timestamp: yesterday })));
  const source = { kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "refund" }], dateRange: { date_from: "-7d" } };
  const made = await page.request.post(`${api}/insights/`, { headers, data: { name: "Refunds", saved: true, query: { kind: "InsightVizNode", source } } });
  expect(made.status()).toBe(201);

  await page.goto(`/project/${data.team.id}/alerts`);
  await page.getByRole("button", { name: "New alert" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name", { exact: true }).fill("Many refunds");
  await dialog.getByLabel("Insight").click();
  await page.getByRole("option", { name: "Refunds" }).click();
  await dialog.getByLabel("Above").fill("1000");
  await dialog.getByRole("button", { name: "Create alert" }).click();
  const panel = page.getByRole("dialog", { name: "Many refunds" });
  await expect(panel.getByRole("list", { name: "History" }).getByRole("listitem")).toHaveCount(1, { timeout: 30_000 });
  await panel.getByLabel("Send to").click();
  await page.getByRole("option", { name: "Webhook" }).click();
  await panel.getByLabel("Webhook address").fill(`${hook.url}/alert`);
  await panel.getByRole("button", { name: "Add", exact: true }).click();
  await expect(panel.getByRole("list", { name: "Chats and webhooks" }).getByRole("listitem")).toHaveCount(1);
  expect(await hook.received()).toEqual([]);

  const id = new URL(page.url()).searchParams.get("alert");
  const threshold = { configuration: { type: "absolute", bounds: { lower: null, upper: 2 } } };
  const changed = await page.request.patch(`${api}/alerts/${id}/`, { headers, data: { threshold } });
  expect(changed.status()).toBe(200);
  await expect.poll(async () => (await hook.received()).length, { timeout: 30_000 }).toBeGreaterThan(0);
  const [{ path, body }] = await hook.received();
  expect(path).toBe("/alert");
  expect(body).toContain("Many refunds");
  await page.reload();
  await expect(panel.getByText("Firing").first()).toBeVisible();
  await shot("alert");
});

test("a subscription made on an insight sends its numbers, by hand and as planned @slow", async ({ page, data, hook, shot }) => {
  // What is due is looked for once a minute.
  test.setTimeout(150_000);
  const yesterday = new Date(Date.now() - 86_400_000);
  await data.capture(["ann", "bob", "eve"].map((distinct_id) => ({ event: "refund", distinct_id, timestamp: yesterday })));
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const source = {
    kind: "TrendsQuery", series: [{ kind: "EventsNode", event: "refund" }], dateRange: { date_from: "-7d" }, trendsFilter: { display: "BoldNumber" },
  };
  const made = await page.request.post(`/api/projects/${data.team.id}/insights/`, { headers, data: { name: "Refunds", saved: true, query: { kind: "InsightVizNode", source } } });
  expect(made.status()).toBe(201);
  const { short_id } = await made.json();

  await page.goto(`/project/${data.team.id}/insights/${short_id}`);
  await page.getByRole("button", { name: "Alerts and subscriptions" }).click();
  await page.getByRole("menuitem", { name: "New subscription" }).click();
  const dialog = page.getByRole("dialog", { name: "New subscription" });
  await dialog.getByLabel("Name", { exact: true }).fill("Refunds of the week");
  await dialog.getByLabel("By", { exact: true }).click();
  await page.getByRole("option", { name: "Slack" }).click();
  await dialog.getByLabel("Webhook address").fill(`${hook.url}/report`);
  await dialog.getByRole("button", { name: "Create subscription" }).click();
  await expect(page.getByText("Subscription created")).toBeVisible();
  await expect.poll(async () => (await hook.received()).length, { timeout: 30_000 }).toBe(1);
  const [first] = await hook.received();
  expect(first.path).toBe("/report");
  expect(first.body).toContain("Refunds of the week");
  expect(first.body).toMatch(/\b3\b/);

  // Its time comes.
  await data.sql(`UPDATE subscriptions SET next_delivery_date = now() - interval '1 minute' WHERE team_id = ${data.team.id};`);
  await expect.poll(async () => (await hook.received()).length, { timeout: 90_000 }).toBe(2);
  expect((await hook.received())[1].path).toBe("/report");

  await page.getByRole("button", { name: "Alerts and subscriptions" }).click();
  await page.getByRole("menuitem", { name: "Its subscriptions" }).click();
  await page.getByRole("link", { name: "Refunds of the week" }).click();
  const history = page.getByRole("dialog", { name: "Refunds of the week" }).getByRole("list", { name: "History" });
  await expect(history.getByText("As planned")).toBeVisible();
  await expect(history.getByText("Sent", { exact: true })).toHaveCount(2, { timeout: 15_000 });
  // The address is a secret, and only its host is shown.
  expect(await page.content()).not.toContain("/report");
  await shot("subscription");
  // It waits for the next week now.
  const next = await data.sql(`SELECT next_delivery_date > now() FROM subscriptions WHERE team_id = ${data.team.id};`);
  expect(next.trim()).toBe("t");
});
