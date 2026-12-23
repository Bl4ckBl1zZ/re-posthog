// Persons, groups, annotations and definitions on the real server.
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

test("finds a person, and shows what it did", async ({ page, data, shot }) => {
  await data.shop(12);
  await data.flags([{ key: "new-checkout", filters: { groups: [{ properties: [], rollout_percentage: 100 }] } }]);
  await page.goto(`/project/${data.team.id}/persons`);
  await expect(page.getByRole("link", { name: "Shopper 4", exact: true })).toBeVisible();
  await shot("persons");
  await page.getByLabel("Search persons").fill("opper 11");
  await expect(page.getByRole("link", { name: "Shopper 4", exact: true })).toBeHidden();
  await page.getByRole("link", { name: "Shopper 11" }).click();
  await expect(page.getByRole("heading", { name: "Shopper 11" })).toBeVisible();
  await expect(page.getByRole("row", { name: /^plan free/ })).toBeVisible();
  await shot("person");
  await page.getByRole("tab", { name: "Events" }).click();
  await page.getByRole("button", { name: "$pageview" }).first().click();
  await expect(page.getByText('"$pathname": "/"')).toBeVisible();
  await shot("person-events");
  await page.keyboard.press("Escape");
  await page.getByRole("tab", { name: "Recordings" }).click();
  await expect(page.getByText("No recordings")).toBeVisible();
  await page.getByRole("tab", { name: "Cohorts" }).click();
  await expect(page.getByText("In no cohort")).toBeVisible();
  await page.getByRole("tab", { name: "Feature flags" }).click();
  await expect(page.getByRole("row", { name: /new-checkout On/ })).toBeVisible();
  await shot("person-flags");
});

test("filters persons by a property", async ({ page, data }) => {
  await data.shop(12);
  const filters = [{ type: "person", key: "plan", value: ["pro"], operator: "exact" }];
  await expect(async () => {
    await page.goto(`/project/${data.team.id}/persons?filters=${encodeURIComponent(JSON.stringify(filters))}`);
    await expect(page.getByRole("link", { name: "Shopper 8", exact: true })).toBeVisible({ timeout: 2000 });
  }).toPass();
  await expect(page.getByRole("link", { name: "Shopper 9", exact: true })).toBeHidden();
});

test("changes, merges, splits and deletes a person", async ({ page, data }) => {
  await data.capture(["ann", "ben"].map((id) => ({ event: "signed up", distinct_id: id, properties: { $set: { name: `Person ${id}` } } })));
  await page.goto(`/project/${data.team.id}/person/ann`);
  await expect(page.getByRole("heading", { name: "Person ann" })).toBeVisible();
  await expect(page).toHaveURL(/\/persons\/[0-9a-f-]{36}/);

  await page.getByRole("button", { name: "Add property" }).click();
  const form = page.getByRole("dialog");
  await form.getByRole("textbox", { name: "Name" }).fill("seats");
  await form.getByLabel("Kind").click();
  await page.getByRole("option", { name: "Number" }).click();
  await form.getByLabel("Value").fill("12");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("row", { name: /^seats 12/ })).toBeVisible();
  await page.getByRole("button", { name: "Remove seats" }).click();
  await page.getByRole("button", { name: "Remove property" }).click();
  await expect(page.getByRole("row", { name: /^seats/ })).toBeHidden();

  await page.getByRole("button", { name: "Merge" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Other person").click();
  await page.getByRole("option", { name: /Person ben/ }).click();
  await dialog.getByRole("button", { name: "Merge" }).click();
  await page.getByRole("tab", { name: "Distinct IDs (2)" }).click();
  await page.getByRole("checkbox", { name: "ben" }).click();
  await page.getByRole("button", { name: "Split off" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Split off" }).click();
  await expect(page.getByRole("tab", { name: "Distinct IDs (1)" })).toBeVisible();

  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("checkbox", { name: /Delete all events too/ }).click();
  await page.getByRole("button", { name: "Delete person" }).click();
  await expect(page).toHaveURL(/\/persons$/);
  await expect(page.getByRole("link", { name: "ben", exact: true })).toBeVisible();
  await expect(page.getByRole("link", { name: "Person ann" })).toBeHidden();
});

test("groups, their events and people", async ({ page, data, shot }) => {
  await data.capture([
    { event: "$groupidentify", distinct_id: "ann", properties: { $group_type: "company", $group_key: "acme/eu", $group_set: { name: "Acme", employees: 40 } } },
    { event: "order placed", distinct_id: "ann", properties: { $groups: { company: "acme/eu" }, $set: { email: "ann@example.test" } } },
    { event: "order placed", distinct_id: "ben", properties: { $set: { email: "ben@example.test" } } },
  ]);
  await page.goto(`/project/${data.team.id}/groups`);
  await page.getByRole("link", { name: "Acme" }).click();
  await expect(page.getByRole("row", { name: /^employees 40/ })).toBeVisible();
  await page.getByRole("button", { name: "Change employees" }).click();
  await page.getByLabel("Value").fill("41");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("row", { name: /^employees 41/ })).toBeVisible();
  await shot("group");
  await page.getByRole("tab", { name: "Events" }).click();
  await expect(page.getByRole("button", { name: "order placed" })).toHaveCount(1);
  await page.getByRole("tab", { name: "People" }).click();
  // Properties of persons reach the queries within a few seconds.
  await expect(async () => {
    await page.getByRole("button", { name: "Refresh" }).click();
    await expect(page.getByRole("link", { name: "ann@example.test" })).toBeVisible({ timeout: 1000 });
  }).toPass({ timeout: 15_000 });
  await expect(page.getByRole("link", { name: "ben@example.test" })).toBeHidden();
  await page.getByRole("link", { name: "ann@example.test" }).click();
  await expect(page.getByRole("heading", { name: "ann@example.test" })).toBeVisible();
  await page.getByRole("tab", { name: "Groups" }).click();
  await expect(page.getByRole("link", { name: "Acme" })).toBeVisible();
  await shot("person-groups");
});

/** Presses a button and gives the lines of the file that the browser saves. */
async function saved(page: Page, press: () => Promise<void>): Promise<string[]> {
  const [file] = await Promise.all([page.waitForEvent("download"), press()]);
  expect(file.suggestedFilename()).toMatch(/^persons-\d{4}-\d\d-\d\d\.csv$/);
  return readFileSync(await file.path(), "utf8").trimEnd().split("\r\n");
}

test("exports persons, those of a cohort and those behind a number", async ({ page, data, shot }) => {
  await data.shop(12);
  await data.capture([{ event: "signed up", distinct_id: "eve", properties: { $set: { name: "=cmd|' /C calc'!A0", plan: "evil" } } }]);
  const count = () => data.api.query(data.team, "SELECT count() FROM persons");
  await expect.poll(count, { timeout: 30_000 }).toEqual([[13]]);
  const button = page.getByRole("button", { name: "Export CSV" });
  await page.goto(`/project/${data.team.id}/persons`);
  const all = await saved(page, () => button.click());
  expect(all[0]).toMatch(/^id,name,distinct_id,/);
  expect(all).toHaveLength(14);
  // A spreadsheet must not run what somebody has sent.
  expect(all.find((line) => line.includes("eve"))).toContain(",'=cmd|' /C calc'!A0,eve,");

  const filters = [{ type: "person", key: "plan", value: ["pro"], operator: "exact" }];
  await page.goto(`/project/${data.team.id}/persons?filters=${encodeURIComponent(JSON.stringify(filters))}`);
  await expect(page.getByRole("link", { name: "Shopper 8", exact: true })).toBeVisible();
  const pro = await saved(page, () => button.click());
  expect(pro.slice(1).map((line) => line.split(",")[1]).sort()).toEqual(["Shopper 0", "Shopper 4", "Shopper 8"]);

  const trends = {
    kind: "TrendsQuery",
    series: [{ kind: "EventsNode", event: "item added", math: "dau" }],
    dateRange: { date_from: "-30d" },
    trendsFilter: { display: "BoldNumber" },
  };
  await page.goto(`/project/${data.team.id}/insights/new?q=${encodeURIComponent(JSON.stringify(trends))}`);
  await page.getByRole("button", { name: "6", exact: true }).click();
  await expect(page.getByText("6 persons")).toBeVisible();
  await shot("insight-export", { phone: false });
  expect(await saved(page, () => button.click())).toHaveLength(7);

  await page.goto(`/project/${data.team.id}/cohorts/new?type=static`);
  await page.getByLabel("Name").fill("Two of them");
  const buffer = Buffer.from("shopper-1\nshopper-2\n");
  await page.getByLabel("CSV file").setInputFiles({ name: "list.csv", mimeType: "text/csv", buffer });
  await page.getByRole("button", { name: "Create cohort" }).click();
  await expect(page.getByText(/2 persons/)).toBeVisible({ timeout: 30_000 });
  await page.getByRole("button", { name: "More", exact: true }).click();
  const members = await saved(page, () => page.getByRole("menuitem", { name: "Export persons as CSV" }).click());
  expect(members.slice(1).map((line) => line.split(",")[2]).sort()).toEqual(["shopper-1", "shopper-2"]);
});

test("deletes several persons at once, with their events", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  await data.shop(6);
  await page.goto(`/project/${data.team.id}/persons`);
  for (const name of ["Shopper 1", "Shopper 2"]) await page.getByRole("checkbox", { name: `Select ${name}` }).click();
  await expect(page.getByRole("status").filter({ hasText: "2 persons selected" })).toBeVisible();
  await shot("persons-selected");
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  await page.getByRole("checkbox", { name: /Delete all their events too/ }).click();
  await page.getByRole("button", { name: "Delete 2 persons" }).click();
  await expect(page.getByRole("link", { name: "Shopper 1", exact: true })).toHaveCount(0);
  await expect(page.getByRole("link", { name: "Shopper 3", exact: true })).toBeVisible();
  // The events go in the background.
  const left = async () => {
    const rows = await data.api.query(data.team, "SELECT DISTINCT distinct_id FROM events ORDER BY distinct_id");
    return rows.flat();
  };
  await expect.poll(left, { timeout: 60_000 }).toEqual(["shopper-0", "shopper-3", "shopper-4", "shopper-5"]);
});

test("writes, changes and deletes an annotation", async ({ page, data, shot }) => {
  await page.goto(`/project/${data.team.id}/annotations`);
  await expect(page.getByText("No annotations yet")).toBeVisible();
  await page.getByRole("button", { name: "New annotation" }).click();
  await page.getByLabel("Text").fill("Version 2 released");
  await page.getByLabel(/^Time/).fill("2026-12-01T14:30");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("row", { name: /Version 2 released 2026-12-01 14:30 This project Test User/ })).toBeVisible();
  await shot("annotations");
  await page.getByRole("button", { name: "Change Version 2 released" }).click();
  await page.getByLabel("Text").fill("Version 2.1 released");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("button", { name: "Delete Version 2.1 released" }).click();
  await page.getByRole("button", { name: "Delete annotation" }).click();
  await expect(page.getByText("No annotations yet")).toBeVisible();
});

test("describes events and properties", async ({ page, data, shot }) => {
  await data.shop(4);
  await page.goto(`/project/${data.team.id}/data-management/events`);
  await expect(async () => {
    await page.reload();
    await expect(page.getByRole("button", { name: "item added" })).toBeVisible({ timeout: 2000 });
  }).toPass();
  await page.getByRole("button", { name: "item added" }).click();
  await page.getByLabel("Description").fill("Something went into the cart");
  await page.getByRole("checkbox", { name: "Verified" }).click();
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("Something went into the cart")).toBeVisible();
  await shot("definitions");
  await page.getByRole("link", { name: "Properties" }).click();
  await page.getByLabel("Search properties").fill("price");
  await page.getByRole("button", { name: "price" }).click();
  await expect(page.getByRole("dialog").getByText("Number")).toBeVisible();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Delete definition" }).click();
  await expect(page.getByText("Nothing found")).toBeVisible();
});
