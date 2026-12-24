// Batch exports, from the page to the files, with the small S3 store of `receiver.mjs`.
import { randomUUID } from "node:crypto";
import { gunzipSync } from "node:zlib";
import { LANE, run } from "../../../tools/test/lib/stack.ts";
import { expect, test as base } from "../fixtures.ts";

const test = base.extend<{ store: { url: string; files(): Promise<[path: string, content: Buffer][]> } }>({
  store: async ({}, use) => {
    const url = `${process.env.E2E_RECEIVER}/s3-${randomUUID()}`;
    const files = async () => Object.entries<string>(await (await fetch(url)).json());
    await use({ url, files: async () => (await files()).map(([path, content]) => [path, Buffer.from(content, "base64")]) });
  },
});

const clickhouse = (text: string) =>
  run("docker", ["exec", "-i", `${LANE}-test-clickhouse`, "clickhouse-client", "--user", "analytics", "--password", "dev", "-d", "analytics"], text);

test("a batch export writes the events of a day to a store", async ({ page, data, store, shot }) => {
  test.setTimeout(90_000);
  await data.capture([
    { event: "order completed", distinct_id: "ann", properties: { total: 12 } },
    { event: "order completed", distinct_id: "bob", properties: { total: 30 } },
    { event: "page seen", distinct_id: "ann" },
  ]);
  // Exports go by the time of arrival, and only days that are over are written.
  const day = new Date(Date.now() - 86_400_000).toISOString().slice(0, 10);
  await clickhouse(`ALTER TABLE events UPDATE created_at = toDateTime64('${day} 12:00:00', 6, 'UTC') WHERE team_id = ${data.team.id} SETTINGS mutations_sync = 1`);

  await page.goto(`/project/${data.team.id}/destinations?tab=exports`);
  await page.getByRole("link", { name: "New export" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Orders to the store");
  await page.getByLabel("Format").click();
  await page.getByRole("option", { name: /JSON lines/ }).click();
  await page.getByLabel("Folder (optional)").fill("shop");
  await page.getByLabel("Bucket").fill("exports");
  await page.getByLabel("Address (optional)").fill(store.url);
  await page.getByLabel("Access key").fill("another-key");
  await page.getByRole("textbox", { name: "Secret key" }).fill("synthetic-secret");
  await page.getByRole("combobox", { name: "Without these events" }).fill("page seen");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Escape");

  await page.getByRole("button", { name: "Test the connection" }).click();
  await expect(page.getByText("The store refused it: InvalidAccessKeyId.")).toBeVisible();
  await page.getByLabel("Access key").fill("synthetic-key");
  await page.getByRole("button", { name: "Test the connection" }).click();
  await expect(page.getByText("A test file could be written.")).toBeVisible();
  expect(await store.files()).toEqual([]);

  await page.getByRole("button", { name: "Create export" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Orders to the store" })).toBeVisible();
  await page.getByRole("tab", { name: "Backfills" }).click();
  await page.getByRole("button", { name: "Start backfill" }).click();
  const dialog = page.getByRole("dialog", { name: "Start backfill" });
  await dialog.getByLabel("Start date").fill(day);
  await dialog.getByLabel("End date").fill(day);
  await dialog.getByRole("button", { name: "Schedule runs" }).click();
  await expect.poll(async () => (await store.files()).length, { timeout: 45_000 }).toBe(1);

  const [[path, content]] = await store.files();
  expect(path).toMatch(new RegExp(`^/exports/shop/${day.replaceAll("-", "/")}/${day}T00-00-00Z--.*\\.jsonl\\.gz$`));
  const lines = gunzipSync(content).toString().trim().split("\n").map((line) => JSON.parse(line));
  expect(lines.map(({ event, distinct_id }) => [event, distinct_id]).sort()).toEqual([["order completed", "ann"], ["order completed", "bob"]]);

  await expect(page.getByRole("table", { name: "Backfills" }).getByText("(1/1 run)")).toBeVisible({ timeout: 20_000 });
  await page.getByRole("tab", { name: "Runs" }).click();
  const files = page.getByRole("table", { name: "Files" });
  await expect(async () => {
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect(files.getByText("Done", { exact: true })).toBeVisible({ timeout: 2000 });
    await expect(files.getByText(path.slice("/exports/".length))).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 20_000 });
  await expect(files.getByRole("cell", { name: "2", exact: true })).toBeVisible();
  // Keys are never shown again.
  expect(await page.content()).not.toContain("synthetic-secret");
  await shot("batch-export");

  // Once more by hand, and the file is written again.
  await files.getByRole("button", { name: "Retry export" }).first().click();
  await page.getByRole("alertdialog", { name: "Retry export?" }).getByRole("button", { name: "Retry", exact: true }).click();
  await expect(page.getByText("The file will be written again")).toBeVisible();
  await expect(async () => {
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect(files.getByText("Done", { exact: true }).first()).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 30_000 });
  await page.getByRole("tab", { name: "Metrics" }).click();
  await expect(page.getByText("Events exported", { exact: true })).toBeVisible();
  await shot("batch-export-metrics");
});
