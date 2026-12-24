// Persons, groups, annotations and definitions on the real server.
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

test("finds a person, and shows what it did", async ({ page, data, shot }) => {
  await data.shop(12);
  await data.flags([{ key: "new-checkout", filters: { groups: [{ properties: [], rollout_percentage: 100 }] } }]);
  await page.goto(`/project/${data.team.id}/persons`);
  await expect(page.getByRole("button", { name: "Shopper 4", exact: true })).toBeVisible();
  await shot("persons");
  await page.getByLabel("Search persons").fill("opper 11");
  await expect(page.getByRole("button", { name: "Shopper 4", exact: true })).toBeHidden();
  // The first click opens a card, and the second one the page.
  const eleven = page.getByRole("button", { name: "Shopper 11", exact: true });
  await eleven.click();
  await eleven.click();
  await expect(page.getByRole("heading", { name: "Shopper 11" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Change plan" })).toContainText("free");
  await shot("person");
  await page.getByRole("tab", { name: "Events" }).click();
  // The shoppers came within two weeks, and the list begins with one day.
  await page.goto(`${page.url()}&date_from=-30d`);
  await page.getByRole("button", { name: "Show more" }).first().click();
  await page.getByRole("tab", { name: "Raw" }).click();
  await expect(page.getByText('"$pathname": "/"')).toBeVisible();
  await shot("person-events");
  await page.getByRole("tab", { name: "Recordings" }).click();
  await expect(page.getByRole("tab", { name: "Recordings" })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByText(/No recordings|recordings? found/i).first()).toBeVisible();
  await page.getByRole("tab", { name: "Cohorts" }).click();
  await expect(page.getByText("No cohorts found")).toBeVisible();
  await page.getByRole("tab", { name: "Feature flags" }).click();
  await expect(page.getByRole("row", { name: /new-checkout .*true Matched/ })).toBeVisible();
  await shot("person-flags");
});

test("filters persons by a property", async ({ page, data }) => {
  await data.shop(12);
  const filters = [{ type: "person", key: "plan", value: ["pro"], operator: "exact" }];
  await expect(async () => {
    await page.goto(`/project/${data.team.id}/persons?filters=${encodeURIComponent(JSON.stringify(filters))}`);
    await expect(page.getByRole("button", { name: "Shopper 8", exact: true })).toBeVisible({ timeout: 2000 });
  }).toPass();
  await expect(page.getByRole("button", { name: "Shopper 9", exact: true })).toBeHidden();
});

test("changes, merges, splits and deletes a person", async ({ page, data }) => {
  await data.capture(["ann", "ben"].map((id) => ({ event: "signed up", distinct_id: id, properties: { $set: { name: `Person ${id}` } } })));
  await page.goto(`/project/${data.team.id}/person/ann`);
  await expect(page.getByRole("heading", { name: "Person ann" })).toBeVisible();
  await expect(page).toHaveURL(/\/persons\/[0-9a-f-]{36}/);

  await page.getByRole("button", { name: "New property" }).click();
  const form = page.getByRole("dialog", { name: "Add new property" });
  await form.getByLabel("Key").fill("seats");
  await form.getByLabel("Value").fill("12");
  await form.getByRole("button", { name: "Save" }).click();
  const seats = page.getByRole("button", { name: "Change seats" });
  await expect(seats).toContainText("12");
  await page.getByRole("button", { name: "Delete seats" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete" }).click();
  await expect(seats).toBeHidden();

  await page.getByRole("button", { name: "Merge" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Other person").click();
  await page.getByRole("option", { name: /Person ben/ }).click();
  await dialog.getByRole("button", { name: "Merge" }).click();
  await page.getByRole("button", { name: "Split IDs" }).click();
  const split = page.getByRole("dialog", { name: "Split IDs" });
  await split.getByRole("radio", { name: /Extract specific distinct IDs/ }).click();
  await split.getByRole("checkbox", { name: "ben" }).click();
  await split.getByRole("button", { name: "Split", exact: true }).click();
  // With one ID there is nothing left to split.
  await expect(page.getByRole("button", { name: "Split IDs" })).toHaveCount(0);

  await page.getByRole("button", { name: "Delete person" }).click();
  const sure = page.getByRole("alertdialog");
  await sure.getByRole("checkbox", { name: "Also delete all corresponding events." }).click();
  await sure.getByRole("textbox").fill("delete");
  await sure.getByRole("button", { name: "Delete person" }).click();
  await expect(page).toHaveURL(/\/persons(\?|$)/);
  await expect(page.getByRole("button", { name: "ben", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Person ann", exact: true })).toBeHidden();
});

test("groups, their events and people", async ({ page, data, shot }) => {
  await data.capture([
    { event: "$groupidentify", distinct_id: "ann", properties: { $group_type: "company", $group_key: "acme/eu", $group_set: { name: "Acme", employees: 40 } } },
    { event: "order placed", distinct_id: "ann", properties: { $groups: { company: "acme/eu" }, $set: { email: "ann@example.test" } } },
    { event: "order placed", distinct_id: "ben", properties: { $set: { email: "ben@example.test" } } },
  ]);
  await page.goto(`/project/${data.team.id}/groups`);
  await page.getByRole("link", { name: "Acme" }).click();
  await page.getByRole("tab", { name: "Properties" }).click();
  const employees = page.getByRole("button", { name: "Change employees" });
  await expect(employees).toContainText("40");
  await employees.click();
  const box = page.getByRole("textbox", { name: "New value of employees" });
  await box.fill("41");
  await box.press("Enter");
  await expect(employees).toContainText("41");
  await shot("group");
  await page.getByRole("tab", { name: "Events" }).click();
  await expect(page.getByRole("table", { name: "Events of Acme" }).getByRole("button", { name: "Show more" })).toHaveCount(1);
  await page.getByRole("tab", { name: "Related people & groups" }).click();
  // Properties of persons reach the queries within a few seconds.
  await expect(async () => {
    await page.reload();
    await expect(page.getByRole("button", { name: "ann@example.test", exact: true })).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 15_000 });
  await expect(page.getByRole("button", { name: "ben@example.test", exact: true })).toBeHidden();
  const ann = page.getByRole("button", { name: "ann@example.test", exact: true });
  await ann.click();
  await ann.click();
  await expect(page.getByRole("heading", { name: "ann@example.test" })).toBeVisible();
  await page.getByRole("tab", { name: "Related groups" }).click();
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
  /** All persons of the list, with all that is known of them. */
  const exportAll = async () => {
    await page.getByRole("button", { name: "Export", exact: true }).click();
    await page.getByRole("menuitem", { name: "Export all persons as CSV" }).click();
    await page.getByRole("menuitem", { name: "All columns", exact: true }).click();
  };
  await page.goto(`/project/${data.team.id}/persons`);
  const all = await saved(page, exportAll);
  expect(all[0]).toMatch(/^id,name,distinct_id,/);
  expect(all).toHaveLength(14);
  // A spreadsheet must not run what somebody has sent.
  expect(all.find((line) => line.includes("eve"))).toContain(",'=cmd|' /C calc'!A0,eve,");

  const filters = [{ type: "person", key: "plan", value: ["pro"], operator: "exact" }];
  await page.goto(`/project/${data.team.id}/persons?filters=${encodeURIComponent(JSON.stringify(filters))}`);
  await expect(page.getByRole("button", { name: "Shopper 8", exact: true })).toBeVisible();
  const pro = await saved(page, exportAll);
  expect(pro.slice(1).map((line) => line.split(",")[1]).sort()).toEqual(["Shopper 0", "Shopper 4", "Shopper 8"]);

  const trends = {
    kind: "TrendsQuery",
    series: [{ kind: "EventsNode", event: "item added", math: "dau" }],
    dateRange: { date_from: "-30d" },
    trendsFilter: { display: "BoldNumber" },
  };
  await page.goto(`/project/${data.team.id}/insights/new?q=${encodeURIComponent(JSON.stringify(trends))}`);
  await page.getByRole("button", { name: "6", exact: true }).click();
  await expect(page.getByText("6 unique persons")).toBeVisible();
  await shot("insight-export", { phone: false });
  expect(await saved(page, () => page.getByRole("button", { name: "Download CSV" }).click())).toHaveLength(7);

  await page.goto(`/project/${data.team.id}/cohorts/new?type=static`);
  await page.getByRole("textbox", { name: "Name" }).fill("Two of them");
  const buffer = Buffer.from("shopper-1\nshopper-2\n");
  await page.getByLabel("CSV file").setInputFiles({ name: "list.csv", mimeType: "text/csv", buffer });
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText(/2 persons/).first()).toBeVisible({ timeout: 30_000 });
  const members = await saved(page, exportAll);
  expect(members.slice(1).map((line) => line.split(",")[2]).sort()).toEqual(["shopper-1", "shopper-2"]);
});

test("deletes several persons at once, with their events", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  await data.shop(6);
  await page.goto(`/project/${data.team.id}/persons`);
  for (const name of ["Shopper 1", "Shopper 2"]) await page.getByRole("checkbox", { name: `Select ${name}` }).click();
  await expect(page.getByRole("group", { name: "Selected rows" }).getByText("2 items selected")).toBeVisible();
  await shot("persons-selected");
  await page.getByRole("group", { name: "Selected rows" }).getByRole("button", { name: "Delete" }).click();
  await page.getByRole("checkbox", { name: "Also delete all corresponding events." }).click();
  await page.getByRole("alertdialog").getByRole("textbox").fill("delete");
  await page.getByRole("button", { name: "Delete 2 persons" }).click();
  await expect(page.getByRole("button", { name: "Shopper 1", exact: true })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Shopper 3", exact: true })).toBeVisible();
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
  await page.getByRole("button", { name: "New annotation" }).first().click();
  await page.getByLabel("Content", { exact: true }).fill("Version 2 released");
  await page.getByLabel(/^Date and time/).fill("2026-12-01T14:30");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("row", { name: /Version 2 released 2026-12-01 14:30 Project Test User/ })).toBeVisible();
  await shot("annotations");
  await page.getByRole("button", { name: "Edit Version 2 released" }).click();
  await page.getByLabel("Content", { exact: true }).fill("Version 2.1 released");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("button", { name: "Delete Version 2.1 released" }).click();
  await expect(page.getByText("No annotations yet")).toBeVisible();
});

test("describes events and properties", async ({ page, data, shot }) => {
  await data.shop(4);
  await page.goto(`/project/${data.team.id}/data-management/events`);
  await expect(async () => {
    await page.reload();
    await expect(page.getByRole("link", { name: "item added", exact: true })).toBeVisible({ timeout: 2000 });
  }).toPass();
  await page.getByRole("button", { name: "Edit item added" }).click();
  const panel = page.getByRole("dialog", { name: /item added/ });
  await panel.getByLabel("Description").fill("Something went into the cart");
  await panel.getByRole("combobox", { name: "Status" }).click();
  await page.getByRole("option", { name: /^Verified/ }).click();
  await panel.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("Something went into the cart")).toBeVisible();
  await shot("definitions");
  await page.goto(`/project/${data.team.id}/data-management/properties?q=price`);
  await page.getByRole("link", { name: "price" }).click();
  await expect(page.getByText("Numeric").first()).toBeVisible();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete definition" }).click();
  await expect(page).toHaveURL(/data-management\/properties/);
  await expect(page.getByRole("link", { name: "price", exact: true })).toHaveCount(0);
});
