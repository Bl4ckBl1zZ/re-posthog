// An experiment from the draft to the variant for everybody, with real SDKs: posthog-js in a
// shop on another origin, posthog-node for the other people.
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { PostHog } from "posthog-node";
import { expect, test } from "../watched.ts";

const KEY = "buy-button";
const PEOPLE = 200;

/** A page that asks for the flag, and sends an event for the button. */
const shop = (api: string, token: string) => `<!doctype html><title>Shop</title><h1>Loading</h1><button id="buy">Buy</button>
<script src="${api}/static/array.js"></script>
<script>
  // Without the filter, headless browsers count as bots and nothing is sent.
  posthog.init(${JSON.stringify(token)}, { api_host: ${JSON.stringify(api)}, opt_out_useragent_filter: true });
  posthog.onFeatureFlags(() => { document.querySelector("h1").textContent = posthog.getFeatureFlag("${KEY}") });
  document.getElementById("buy").onclick = () => posthog.capture("order paid");
</script>`;

test("an experiment from the draft to the variant for everybody", async ({ page, data, browser, baseURL, shot }) => {
  test.setTimeout(120_000);
  const { token } = data.team;
  const api = baseURL ?? "";
  await page.goto(`/project/${data.team.id}/experiments/new`);
  await page.getByRole("textbox", { name: "Name" }).fill("Buy button");
  await expect(page.getByLabel("Feature flag key")).toHaveValue(KEY);
  await shot("experiment-new-about");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("region", { name: "Traffic preview" })).toBeVisible();
  await shot("experiment-new-variants");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("heading", { name: "How to measure impact?" })).toBeVisible();
  await shot("experiment-new-analytics");
  // What was typed survives a reload.
  await page.reload();
  await page.getByRole("button", { name: "Save as draft" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Buy button" })).toBeVisible();

  await page.getByRole("button", { name: "Add primary metric" }).click();
  await page.getByRole("menuitem", { name: "Single-use metric" }).click();
  const dialog = page.getByRole("dialog", { name: "Create new primary metric" });
  await dialog.getByRole("textbox", { name: "Name" }).fill("Paid orders");
  await dialog.getByRole("combobox", { name: /^Event/ }).click();
  // No event has this name yet.
  await page.getByRole("combobox", { name: "Search events and actions" }).fill("order paid");
  await page.getByRole("option", { name: /^order paid/ }).click();
  await dialog.getByRole("button", { name: "Save metric" }).click();
  await expect(dialog).toHaveCount(0);
  await page.getByRole("button", { name: "Launch", exact: true }).click();
  await expect(page.getByText("Running", { exact: true })).toBeVisible();
  await shot("experiment-empty");

  const people = { control: [] as string[], test: [] as string[] };
  const site = createServer((_, answer) => answer.writeHead(200, { "content-type": "text/html" }).end(shop(api, token)));
  await new Promise<void>((listening) => void site.listen(0, "127.0.0.1", listening));
  const context = await browser.newContext();
  try {
    const visitor = await context.newPage();
    await visitor.goto(`http://127.0.0.1:${(site.address() as AddressInfo).port}/`);
    await expect(visitor.getByRole("heading")).toHaveText(/^(control|test)$/, { timeout: 20_000 });
    const variant = (await visitor.getByRole("heading").textContent()) as keyof typeof people;
    people[variant].push((await visitor.evaluate("posthog.get_distinct_id()")) as string);
    await visitor.getByRole("button", { name: "Buy" }).click();
    // What it holds back, it sends after 3 seconds.
    await expect
      .poll(async () => (await data.api.events(data.team)).filter(({ event }) => event === "order paid").length, { timeout: 30_000 })
      .toBe(1);
  } finally {
    await context.close();
    site.close();
  }

  const sdk = new PostHog(token, { host: api });
  for (let index = 0; index < PEOPLE; index++) {
    const person = `shopper-${index}`;
    const variant = await sdk.getFeatureFlag(KEY, person);
    expect(["control", "test"]).toContain(variant);
    people[variant as keyof typeof people].push(person);
  }
  // One in five of the control group pays, and three in five of the others. The one who came
  // with a browser has paid already, and is the first.
  const paid = { control: 0, test: 0 };
  for (const variant of ["control", "test"] as const) {
    for (const [index, person] of people[variant].entries()) {
      if (index % 5 >= (variant === "control" ? 1 : 3)) continue;
      paid[variant]++;
      if (person.startsWith("shopper-")) sdk.capture({ distinctId: person, event: "order paid" });
    }
  }
  await sdk.shutdown();
  const total = paid.control + paid.test;
  await expect
    .poll(async () => (await data.api.events(data.team)).filter(({ event }) => event === "order paid").length, { timeout: 30_000 })
    .toBe(total);

  // All results of the page at once.
  await page.getByRole("region", { name: "About this experiment" }).getByRole("button", { name: /^Refresh/ }).click();
  const results = page.getByRole("table", { name: "Results of Paid orders" });
  const share = (variant: keyof typeof people) =>
    new Intl.NumberFormat("en", { style: "percent", maximumFractionDigits: 2 }).format(paid[variant] / people[variant].length);
  for (const variant of ["control", "test"] as const) {
    const row = results.getByRole("row", { name: new RegExp(`^${variant}`) });
    await expect(row).toContainText(String(people[variant].length));
    await expect(row).toContainText(share(variant));
  }
  await expect(results.getByText("Better")).toBeVisible();
  // The event has arrived by now, and the page must not say otherwise.
  await expect(page.getByText("Metrics use events that never arrived")).toHaveCount(0);
  const table = page.getByRole("table", { name: "Primary metrics", exact: true });
  await expect(table.getByRole("row", { name: /test/ })).toContainText(share("test"));
  await page.getByRole("button", { name: /^Exposures/ }).click();
  const exposures = page.getByRole("table", { name: "Total exposures" });
  for (const variant of ["control", "test"] as const) {
    await expect(exposures.getByRole("row", { name: new RegExp(`^${variant}`) })).toContainText(String(people[variant].length));
  }
  await shot("experiment-results");

  const answerFor = async (person: string) => {
    const answer = await page.request.post("/flags/?v=2", { data: { api_key: token, distinct_id: person } });
    return (await answer.json()).flags[KEY];
  };
  const [someone = ""] = people.control.filter((person) => person.startsWith("shopper-"));
  expect(await answerFor(someone)).toMatchObject({ enabled: true, variant: "control" });
  for (const tab of ["Settings", "Code", "Variants", "Recordings", "User feedback", "History"]) {
    await page.getByRole("tab", { name: tab, exact: true }).click();
    await shot(`experiment-${tab.toLowerCase().replace(" ", "-")}`);
  }
  await page.getByRole("button", { name: "End experiment" }).click();
  const end = page.getByRole("dialog", { name: "End experiment" });
  await end.getByRole("combobox", { name: "Variant to keep (optional)" }).click();
  await page.getByRole("option", { name: "test", exact: true }).click();
  await end.getByRole("combobox", { name: "Conclusion" }).click();
  await page.getByRole("option", { name: /^Won/ }).click();
  await end.getByRole("button", { name: "End experiment" }).click();
  await expect(page.getByText("Complete", { exact: true }).first()).toBeVisible();
  await expect.poll(async () => (await answerFor(someone)).variant, { timeout: 10_000 }).toBe("test");
  expect(await answerFor("somebody new")).toMatchObject({ enabled: true, variant: "test" });
  await shot("experiment-shipped");
});
