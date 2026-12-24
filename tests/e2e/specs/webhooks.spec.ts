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

test("somebody tries a destination with an event of theirs before it runs", async ({ page, data, hook, shot }) => {
  test.setTimeout(60_000);
  await data.capture([{ event: "order completed", distinct_id: "ann", properties: { total: 12 } }]);
  await page.goto(`/project/${data.team.id}/destinations/new?template=webhook&event=order%20completed`);
  await expect(page.getByRole("list", { name: "Events that are sent" })).toContainText("order completed");
  await page.getByRole("textbox", { name: "Address" }).fill(`${hook.url}/test`);
  const event = page.getByLabel("Event to test with");
  // It may take a moment until the event is stored.
  await expect(async () => {
    if (await event.isVisible()) await page.getByRole("button", { name: "Close", exact: true }).click();
    await page.getByRole("button", { name: "Start testing" }).click();
    await expect(event).toHaveValue(/"total": 12/, { timeout: 5000 });
  }).toPass({ timeout: 30_000 });
  await event.fill((await event.inputValue()).replace('"total": 12', '"total": 99'));

  // First only a look at it.
  await page.getByRole("switch", { name: "Make real HTTP requests" }).click();
  await page.getByRole("button", { name: "Send a test" }).click();
  await expect(page.getByText("this would be sent")).toBeVisible();
  expect(await hook.received()).toEqual([]);
  await page.getByRole("switch", { name: "Make real HTTP requests" }).click();
  await page.getByRole("button", { name: "Send a test" }).click();
  await expect(page.getByText("It worked with “order completed”.")).toBeVisible();
  const received = await hook.received();
  expect(received).toHaveLength(1);
  expect(JSON.parse(received[0].body).event.properties).toMatchObject({ total: 99 });
  await shot("destination-test");

  // It starts switched off, and nothing is sent.
  await page.getByRole("switch", { name: "Enable destination" }).click();
  await page.getByRole("button", { name: "Create destination" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Webhook" })).toBeVisible();
  await page.goto(`/project/${data.team.id}/destinations`);
  const row = page.getByRole("row", { name: /Webhook/ });
  await expect(row.getByText("Paused")).toBeVisible();
  await row.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await expect(row).toHaveCount(0);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(row).toBeVisible();
});

test("a mapping gives some events another content, and one goes on after so many events", async ({ page, data, hook, shot }) => {
  test.setTimeout(120_000);
  await page.goto(`/project/${data.team.id}/destinations/new?template=webhook`);
  await page.getByRole("textbox", { name: "Address" }).fill(`${hook.url}/mapped`);
  await page.getByRole("button", { name: "Add mapping" }).click();
  const mapping = page.getByRole("group", { name: "Mapping 1" });
  await mapping.getByRole("button", { name: "Add event matcher" }).click();
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type("order completed");
  await page.getByRole("option", { name: /order completed/ }).first().click();
  await expect(mapping.getByRole("list", { name: "Events of Mapping 1" })).toContainText("order completed");
  await mapping.getByRole("textbox", { name: /^Body/ }).fill('{"paid": "{event.properties.total}"}');
  await page.getByRole("button", { name: "Create destination" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Webhook" })).toBeVisible();
  // It is there after loading again, and the test uses it.
  await page.reload();
  await expect(mapping.getByRole("textbox", { name: /^Body/ })).toHaveValue(/"paid"/);
  await shot("destination-mapping");
  await expect(async () => {
    await data.capture([{ event: "order completed", distinct_id: "ann", properties: { total: 12 } }, { event: "left", distinct_id: "ann" }]);
    await expect.poll(async () => (await hook.received()).length, { timeout: 5000 }).toBeGreaterThan(1);
  }).toPass({ timeout: 40_000 });
  const bodies = (await hook.received()).map(({ body }) => JSON.parse(body));
  expect(bodies.filter((body) => "paid" in body).map(({ paid }) => String(paid))).toContain("12");
  expect(bodies.filter((body) => body.event).map(({ event }) => event.event)).toContain("left");
  expect(bodies.some((body) => body.event?.event === "order completed"), "only the content of the mapping").toBe(false);

  // Once an hour for each person, or after so many events. The page offers 1,000 and more, so a small number comes from the API.
  await page.getByRole("combobox", { name: "Trigger options" }).click();
  await page.getByRole("option", { name: "Run once per person per interval" }).click();
  await page.getByRole("combobox", { name: "Or until" }).click();
  await page.getByRole("option", { name: "1,000 events" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Changes saved")).toBeVisible();
  const id = page.url().match(/destinations\/([\w-]{36})/)?.[1];
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const address = `/api/projects/${data.team.id}/destinations/${id}`;
  expect((await (await page.request.get(address, { headers })).json()).masking).toMatchObject({ by: "person", seconds: 1800, events: 1000 });
  const changed = await page.request.patch(address, { headers, data: { masking: { by: "person", seconds: 3600, events: 3 } } });
  expect(changed.status(), await changed.text()).toBe(200);
  await page.reload();
  await expect(page.getByRole("combobox", { name: "Or until" })).toContainText("3 events");
  const sent = async () => (await hook.received()).filter(({ body }) => body.includes('"again"')).length;
  // The ingestion hears of the change a moment later.
  await page.waitForTimeout(5000);
  for (let number = 0; number < 7; number++) await data.capture([{ event: "again", distinct_id: "zoe" }]);
  // The 1st, the 4th and the 7th.
  await expect.poll(sent, { timeout: 20_000 }).toBe(3);
  await page.waitForTimeout(2000);
  expect(await sent()).toBe(3);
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
  await dialog.getByLabel("More than").fill("1000");
  // Then when it is checked, who gets told, and a last look at all of it.
  for (const next of ["Quiet hours", "Webhook address"]) {
    await dialog.getByRole("button", { name: "Continue" }).click();
    await expect(dialog.getByText(next).first()).toBeVisible();
  }
  await dialog.getByLabel("Send to").click();
  await page.getByRole("option", { name: "Webhook" }).click();
  await dialog.getByLabel("Webhook address").fill(`${hook.url}/alert`);
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog.getByRole("list", { name: "Added with this form" }).getByRole("listitem")).toHaveCount(1);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByRole("button", { name: "Create alert" }).click();
  await page.getByRole("link", { name: "Many refunds" }).click();
  const panel = page.getByRole("dialog", { name: "Edit alert" });
  await panel.getByRole("tab", { name: "Notify" }).click();
  await expect(panel.getByRole("list", { name: "Chats and webhooks" }).getByRole("listitem")).toHaveCount(1);
  await panel.getByRole("tab", { name: "History" }).click();
  // The heading and the first check.
  await expect(async () => {
    await page.reload();
    await panel.getByRole("tab", { name: "History" }).click();
    await expect(panel.getByRole("table", { name: "History" }).getByRole("row")).toHaveCount(2, { timeout: 2000 });
  }).toPass({ timeout: 30_000 });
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
  await page.getByRole("button", { name: "Monitor" }).click();
  await page.getByRole("menuitem", { name: /^Subscriptions/ }).click();
  await page.getByRole("button", { name: "Create subscription" }).click();
  const dialog = page.getByRole("dialog", { name: "New subscription" });
  await dialog.getByLabel("Name", { exact: true }).fill("Refunds of the week");
  await expect(dialog.getByRole("switch", { name: "Send a test run now" })).toBeChecked();
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByLabel("Send to").click();
  await page.getByRole("option", { name: "Slack" }).click();
  await dialog.getByLabel("Slack webhook URL").fill(`${hook.url}/report`);
  // To the schedule, and to a last look.
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog.getByLabel("Frequency")).toBeVisible();
  await dialog.getByRole("button", { name: "Continue" }).click();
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

  await page.goto(`/project/${data.team.id}/subscriptions`);
  await page.getByRole("link", { name: "Refunds of the week" }).click();
  const history = page.getByRole("region", { name: "Delivery history" }).getByRole("table", { name: "Deliveries" });
  // The first try and the planned one, below the heading.
  await expect(async () => {
    await page.reload();
    await expect(history.getByText("Completed", { exact: true })).toHaveCount(2, { timeout: 2000 });
  }).toPass({ timeout: 15_000 });
  // The address is a secret, and only its host is shown.
  expect(await page.content()).not.toContain("/report");
  await shot("subscription");
  // It waits for the next week now.
  const next = await data.sql(`SELECT next_delivery_date > now() FROM subscriptions WHERE team_id = ${data.team.id};`);
  expect(next.trim()).toBe("t");
});
