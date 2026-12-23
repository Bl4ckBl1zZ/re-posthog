// Prompts and the MCP server, used with exactly what their pages show to copy.
import type { Page } from "@playwright/test";
import { seedAccounts } from "../../../tools/test/lib/seed.ts";
import { type Data, expect, test } from "../fixtures.ts";

async function newPrompt(page: Page, data: Data, name: string, text: string) {
  await page.goto(`/project/${data.team.id}/ai/prompts`);
  await page.getByRole("button", { name: "New prompt" }).click();
  const dialog = page.getByRole("dialog", { name: "New prompt" });
  await dialog.getByLabel("Name", { exact: true }).fill(name);
  await dialog.getByLabel("Prompt", { exact: true }).fill(text);
  await dialog.getByRole("button", { name: "Create prompt" }).click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Version 1", exact: true })).toBeVisible();
}

const editor = (page: Page) => page.getByRole("textbox", { name: "Prompt", exact: true });

async function publish(page: Page, text: string, version: number) {
  await editor(page).fill(text);
  await page.getByRole("button", { name: `Publish version ${version}` }).click();
}

async function setLabel(page: Page, label: string, version: number) {
  await page.getByLabel(`Put a label on version ${version}`).fill(label);
  await page.getByRole("button", { name: "Set label" }).click();
  await expect(page.getByRole("list", { name: "Labels" })).toContainText(`${label} on version ${version}`);
}

/** Like a program, with the address of the example on the page. */
async function fetcher(page: Page, data: Data) {
  const example = await page.getByRole("region", { name: "Example" }).textContent();
  const address = example?.match(/'(http[^']+)'/)?.[1];
  if (!address) throw new Error(`no address in ${example}`);
  return async (more = ""): Promise<{ status: number; prompt?: unknown }> => {
    const answer = await fetch(address + more, { headers: { authorization: `Bearer ${data.accounts.apiKey}` } });
    return { status: answer.status, prompt: (await answer.json()).prompt };
  };
}

test("a program gets the version of a prompt that has the label", async ({ page, data, shot }) => {
  await newPrompt(page, data, "greeting", "Say hello.");
  const get = await fetcher(page, data);
  await setLabel(page, "production", 1);
  await publish(page, "Say hello, politely.", 2);
  await expect(page.getByRole("heading", { name: "Version 2", exact: true })).toBeVisible();
  await expect.poll(() => get()).toEqual({ status: 200, prompt: "Say hello, politely." });
  expect(await get("&label=production")).toEqual({ status: 200, prompt: "Say hello." });
  await setLabel(page, "production", 2);
  await expect.poll(() => get("&label=production")).toEqual({ status: 200, prompt: "Say hello, politely." });
  await shot("prompt");
});

test("two people who edit one prompt do not overwrite each other", async ({ page, data, context }) => {
  await newPrompt(page, data, "greeting", "Say hello.");
  const other = await context.newPage();
  await other.goto(page.url());
  await expect(editor(other)).toHaveValue("Say hello.");
  await publish(page, "The first one.", 2);
  await expect(page.getByRole("heading", { name: "Version 2", exact: true })).toBeVisible();
  const refused = other.waitForResponse((answer) => answer.request().method() !== "GET" && answer.url().includes("/llm_prompts/"));
  await publish(other, "The second one.", 2);
  expect((await refused).status()).toBe(409);
  await expect(other.getByText("Somebody else has published a newer version.")).toBeVisible();
  // What somebody has typed is not lost.
  await expect(editor(other)).toHaveValue("The second one.");
  const get = await fetcher(page, data);
  expect(await get()).toEqual({ status: 200, prompt: "The first one." });
});

test("a prompt contains another one, and is gone when it is archived", async ({ page, data }) => {
  await newPrompt(page, data, "tone", "Be kind.");
  const tone = page.url();
  await setLabel(page, "production", 1);
  const text = "Answer. @@@prompt:name=tone|label=production@@@";
  await newPrompt(page, data, "support", text);
  await expect(editor(page)).toHaveValue(text);
  const get = await fetcher(page, data);
  expect(await get()).toEqual({ status: 200, prompt: "Answer. Be kind." });
  await page.goto(tone);
  await page.getByRole("list", { name: "Contained in" }).getByRole("link", { name: "support" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "support" })).toBeVisible();

  await page.getByRole("button", { name: "Archive" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Archive prompt" }).click();
  const list = page.getByRole("table", { name: "Prompts" });
  await expect(list.getByRole("link", { name: "tone" })).toBeVisible();
  await expect(list.getByRole("link", { name: "support" })).toHaveCount(0);
  await expect.poll(async () => (await get()).status).toBe(404);
  await newPrompt(page, data, "support", "From the start.");
  await expect.poll(() => get()).toEqual({ status: 200, prompt: "From the start." });
});

test("an assistant connects with what the page shows", async ({ page, data, shot }) => {
  test.setTimeout(60_000);
  /** Makes a key on its page, which shows it once. */
  const newKey = async (label: string, access: "Read" | "Read and write") => {
    await page.goto(`/project/${data.team.id}/ai/mcp`);
    await page.getByRole("link", { name: "API keys" }).last().click();
    await page.getByRole("button", { name: "New key" }).click();
    const dialog = page.getByRole("dialog", { name: "New key" });
    await dialog.getByLabel("Name", { exact: true }).fill(label);
    await dialog.getByRole("combobox", { name: "Access", exact: true }).click();
    await page.getByRole("option", { name: /^Limited/ }).click();
    await dialog.getByRole("combobox", { name: "Access to Feature flags" }).click();
    await page.getByRole("option", { name: access, exact: true }).click();
    await dialog.getByRole("button", { name: "Create key" }).click();
    const shown = page.getByRole("dialog", { name: "Copy your key now" });
    const key = await shown.locator("code").textContent();
    await shown.getByRole("button", { name: "I have copied it" }).click();
    return key ?? "";
  };
  const writer = await newKey("Assistant", "Read and write");
  const reader = await newKey("Only looks", "Read");

  await page.goto(`/project/${data.team.id}/ai/mcp`);
  const file = await page.getByRole("region", { name: "Configuration file" }).textContent();
  await shot("mcp");
  const { url, headers } = JSON.parse(file ?? "").mcpServers.analytics;
  let id = 0;
  const call = async (key: string, method: string, params: unknown) => {
    const answer = await fetch(url, {
      method: "POST",
      headers: {
        authorization: headers.Authorization.replace("<your key>", key),
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }),
    });
    expect(answer.status).toBe(200);
    return (await answer.json()).result;
  };
  const tool = async (key: string, name: string, args: object = {}) => {
    const result = await call(key, "tools/call", { name, arguments: { project_id: data.team.id, ...args } });
    return { failed: result.isError === true, text: String(result.content[0].text) };
  };
  const client = { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "test", version: "1" } };
  expect((await call(writer, "initialize", client)).serverInfo).toBeTruthy();
  const names = async (key: string) => (await call(key, "tools/list", {})).tools.map((one: { name: string }) => one.name);
  expect(await names(writer)).toEqual(expect.arrayContaining(["feature-flag-get-all", "create-feature-flag"]));

  const flag = (key: string) => ({ key, name: key, active: false, filters: { groups: [{ properties: [], rollout_percentage: 100 }] } });
  expect(await tool(writer, "create-feature-flag", flag("by-assistant"))).toMatchObject({ failed: false });
  const read = await tool(reader, "feature-flag-get-all");
  expect(read).toMatchObject({ failed: false });
  expect(read.text).toContain("by-assistant");

  // A key that may only read changes nothing, and does not even see the tool.
  expect(await names(reader)).not.toContain("create-feature-flag");
  expect(await tool(reader, "create-feature-flag", flag("not-allowed"))).toMatchObject({ failed: true });
  // Nor does a key of somebody else see anything.
  const stranger = await seedAccounts({ sql: data.sql }, ["Other shop"]);
  const foreign = await tool(stranger.apiKey, "feature-flag-get-all");
  expect(foreign.failed).toBe(true);
  expect(foreign.text).not.toContain("by-assistant");
  await page.goto(`/project/${data.team.id}/feature_flags`);
  await expect(page.getByRole("link", { name: /by-assistant/ })).toBeVisible();
  await expect(page.getByRole("link", { name: /not-allowed/ })).toHaveCount(0);
});
