// Batch exports, from the page to the files, with a small S3 store of the test.
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { gunzipSync } from "node:zlib";
import { LANE, run } from "../../../tools/test/lib/stack.ts";
import { expect, test as base } from "../fixtures.ts";

interface Store {
  url: string;
  files: Map<string, Buffer>;
  /** Answers like for a wrong key. */
  refuses: boolean;
}

const KEY = "synthetic-key";

const test = base.extend<{ store: Store }>({
  store: async ({}, use) => {
    const files = new Map<string, Buffer>();
    const uploads = new Map<string, Map<number, Buffer>>();
    const store: Store = { url: "", files, refuses: false };
    const server = createServer(async (request, response) => {
      const chunks: Buffer[] = [];
      for await (const chunk of request) chunks.push(chunk);
      const body = Buffer.concat(chunks);
      const { pathname, searchParams } = new URL(request.url ?? "/", "http://store");
      const path = decodeURIComponent(pathname);
      const upload = searchParams.get("uploadId");
      const answer = (status: number, xml = "") => response.writeHead(status, { "content-type": "application/xml", etag: '"e"' }).end(xml);
      const isSigned = request.headers.authorization?.includes(`Credential=${KEY}/`);
      if (store.refuses || !isSigned) return answer(403, "<Error><Code>SignatureDoesNotMatch</Code></Error>");
      if (request.method === "POST" && searchParams.has("uploads")) {
        const id = `upload-${uploads.size}`;
        uploads.set(id, new Map());
        return answer(200, `<InitiateMultipartUploadResult><UploadId>${id}</UploadId></InitiateMultipartUploadResult>`);
      }
      const parts = uploads.get(upload ?? "");
      if (request.method === "PUT" && parts) parts.set(Number(searchParams.get("partNumber")), body);
      else if (request.method === "PUT") files.set(path, body);
      else if (request.method === "POST" && parts) {
        // A file is there when its upload is complete, and not before.
        files.set(path, Buffer.concat([...parts].sort(([a], [b]) => a - b).map(([, part]) => part)));
        return answer(200, `<CompleteMultipartUploadResult><ETag>"e"</ETag></CompleteMultipartUploadResult>`);
      } else if (request.method === "DELETE") {
        if (!parts) files.delete(path);
        return answer(204);
      }
      return answer(200);
    });
    const host = process.env.E2E_OUTSIDE ?? "127.0.0.1";
    await new Promise<void>((resolve) => server.listen(0, host, resolve));
    store.url = `http://${host}:${(server.address() as AddressInfo).port}`;
    await use(store);
    server.closeAllConnections();
    server.close();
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
  await page.getByLabel("Access key").fill(KEY);
  await page.getByRole("textbox", { name: "Secret key" }).fill("synthetic-secret");
  await page.getByRole("combobox", { name: "Without these events" }).fill("page seen");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Escape");

  store.refuses = true;
  await page.getByRole("button", { name: "Test the connection" }).click();
  await expect(page.getByText("The store refused it: SignatureDoesNotMatch.")).toBeVisible();
  store.refuses = false;
  await page.getByRole("button", { name: "Test the connection" }).click();
  await expect(page.getByText("A test file could be written.")).toBeVisible();
  expect([...store.files.keys()]).toEqual([]);

  await page.getByRole("button", { name: "Create export" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Orders to the store" })).toBeVisible();
  await page.getByRole("button", { name: "Export older events" }).click();
  const dialog = page.getByRole("dialog", { name: "Export older events" });
  await dialog.getByLabel("First day").fill(day);
  await dialog.getByLabel("Last day").fill(day);
  await dialog.getByRole("button", { name: "Export", exact: true }).click();
  await expect.poll(() => store.files.size, { timeout: 45_000 }).toBe(1);

  const [[path, content]] = store.files;
  expect(path).toMatch(new RegExp(`^/exports/shop/${day.replaceAll("-", "/")}/${day}T00-00-00Z--.*\\.jsonl\\.gz$`));
  const lines = gunzipSync(content).toString().trim().split("\n").map((line) => JSON.parse(line));
  expect(lines.map(({ event, distinct_id }) => [event, distinct_id]).sort()).toEqual([["order completed", "ann"], ["order completed", "bob"]]);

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
});
