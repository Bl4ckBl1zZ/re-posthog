// Cohorts and actions, with members that the real server found.
import type { Page } from "@playwright/test";
import type { Data } from "../fixtures.ts";
import { expect, test } from "../watched.ts";

const heading = (page: Page, name: string) => page.getByRole("heading", { level: 1, name, exact: true });
const persons = (page: Page) => page.getByRole("table", { name: "Persons" });
/** The job of a calculation runs a moment later. */
const SOON = { timeout: 30_000 };
/** How many are in the cohort. */
const counted = (page: Page, count: number) => expect(page.getByRole("heading", { name: `Persons in this cohort (${count})` })).toBeVisible(SOON);
const nameBox = (page: Page) => page.getByRole("textbox", { name: "Name", exact: true });
const save = (page: Page) => page.getByRole("button", { name: "Save", exact: true }).click();
/** The menu of a row in a list. */
async function menuOf(page: Page, name: string, item: string) {
  await page.getByRole("row").filter({ has: page.getByRole("link", { name, exact: true }) }).getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: item }).click();
}
const address = (page: string, query: unknown) => `${page}?q=${encodeURIComponent(JSON.stringify(query))}`;

/** Cohorts are about persons, and these are stored a moment after their events. */
async function shop(data: Data, users = 40) {
  await data.shop(users);
  const persons = () => data.api.query(data.team, "SELECT count() FROM persons");
  await expect.poll(persons, SOON).toEqual([[users]]);
}

async function pick(page: Page, box: string, search: string, option = search) {
  await page.getByRole("combobox", { name: box, exact: true }).click();
  // The box for searching opens with the list.
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type(search);
  await page.getByRole("option", { name: option, exact: true }).click();
}

test("cohorts by criteria find the persons, and follow a change", async ({ page, data, shot }) => {
  await shop(data);
  await page.goto(`/project/${data.team.id}/cohorts`);
  await page.getByRole("link", { name: "New cohort" }).first().click();
  await nameBox(page).fill("Buyers");
  await pick(page, "Event or action", "order completed");
  await save(page);
  await expect(heading(page, "Buyers")).toBeVisible();
  // Every fourth of 40 shoppers.
  await counted(page, 10);
  await expect(persons(page).getByRole("row")).toHaveCount(11);
  await expect(persons(page).getByRole("button", { name: "Shopper 36", exact: true })).toBeVisible();
  await shot("cohort");

  await page.getByRole("combobox", { name: "People who", exact: true }).click();
  await page.getByRole("option", { name: "Did not complete event", exact: true }).click();
  await page.getByRole("button", { name: "Add criteria", exact: true }).click();
  await page.getByRole("combobox", { name: "People who", exact: true }).nth(1).click();
  await page.getByRole("option", { name: "Have the property", exact: true }).click();
  await pick(page, "Property", "plan");
  await page.getByRole("combobox", { name: "Values" }).fill("free");
  await page.getByRole("option", { name: "free", exact: true }).click();
  await page.keyboard.press("Escape");
  await save(page);
  await counted(page, 30);
  await page.getByRole("tab", { name: "History" }).click();
  // Both calculations, the newest first.
  const past = page.getByRole("table", { name: "Last calculations" }).getByRole("row");
  await expect(past.nth(1).getByRole("cell", { name: "30", exact: true })).toBeVisible();
  await expect(past.nth(2).getByRole("cell", { name: "10", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Overview" }).click();
  await page.reload();
  await counted(page, 30);
  await expect(page.getByRole("combobox", { name: "Property of person" })).toContainText("plan");
});

test("a list of persons is uploaded, changed, used and deleted", async ({ page, data, shot }) => {
  await shop(data, 4);
  await page.goto(`/project/${data.team.id}/cohorts/new?type=static`);
  await nameBox(page).fill("Testers");
  const buffer = Buffer.from("name,distinct_id\nA,shopper-0\nB,shopper-1\nC,nobody\n");
  await page.getByLabel("CSV file").setInputFiles({ name: "list.csv", mimeType: "text/csv", buffer });
  await save(page);
  await expect(page.getByText(/1 of the 3 IDs/)).toBeVisible();
  await expect(persons(page).getByRole("button", { name: "Shopper 1", exact: true })).toBeVisible();
  await shot("cohort-static");
  await page.getByRole("button", { name: "Remove Shopper 1 from cohort" }).click();
  await page.getByRole("alertdialog", { name: "Remove person from cohort" }).getByRole("button", { name: "Remove" }).click();
  await expect(persons(page).getByRole("button", { name: "Shopper 1", exact: true })).toHaveCount(0);
  await counted(page, 1);

  // Another cohort uses it, so it cannot be deleted.
  await page.goto(`/project/${data.team.id}/cohorts/new`);
  await nameBox(page).fill("Others");
  await page.getByRole("combobox", { name: "People who", exact: true }).click();
  await page.getByRole("option", { name: "Not in cohort" }).click();
  await pick(page, "Cohort", "Testers");
  await save(page);
  await counted(page, 3);
  await page.goto(`/project/${data.team.id}/cohorts`);
  const dialog = page.getByRole("dialog", { name: "Delete cohort?" });
  const button = dialog.getByRole("button", { name: "Delete cohort" });
  await menuOf(page, "Testers", "Delete cohort");
  await expect(dialog.getByText(/cannot be deleted while something uses it/)).toBeVisible();
  await expect(dialog.getByRole("link", { name: "Others" })).toBeVisible();
  await expect(button).toBeDisabled();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  for (const name of ["Others", "Testers"]) {
    await menuOf(page, name, "Delete cohort");
    await button.click();
    await expect(page.getByRole("link", { name, exact: true })).toHaveCount(0);
  }
});

test("an action is made and used in a cohort", async ({ page, data, shot }) => {
  await shop(data);
  // The page shows what matches in the last 24 hours, and nobody ordered since yesterday for sure.
  const today = [0, 1, 20].map((user) => ({ event: "order completed", distinct_id: `shopper-${user}`, properties: { total: user === 1 ? 6 : 5 } }));
  await data.capture(today);
  await page.goto(`/project/${data.team.id}/actions/new`);
  await nameBox(page).fill("Dear order");
  await page.getByRole("radio", { name: "Other events" }).click();
  await pick(page, "Event name", "order completed");
  await page.getByRole("button", { name: "Filter", exact: true }).click();
  await expect(page.locator("input:focus")).toBeVisible();
  await page.keyboard.type("total");
  await page.getByRole("option", { name: "total", exact: true }).first().click();
  await page.getByRole("combobox", { name: "Values" }).fill("5");
  await page.getByRole("option").filter({ hasText: /^5/ }).first().click();
  // A new filter counts from here on.
  await page.getByRole("button", { name: "Done", exact: true }).click();
  // Of shoppers 0 and 20, now and before: the total is 5 plus the last digit.
  await expect(page.getByText(/^[2-9] events of the last 24 hours match\.$/)).toBeVisible();
  await expect(page.getByRole("table", { name: "Matching events" }).getByText(/^shopper.20$/i).first()).toBeVisible();
  await expect(page.getByRole("table", { name: "Matching events" }).getByText(/^shopper.1$/i)).toHaveCount(0);
  await shot("action");
  await save(page);
  await expect(heading(page, "Dear order")).toBeVisible();
  await page.goto(`/project/${data.team.id}/actions`);
  await page.getByRole("button", { name: "Pin Dear order" }).click();
  await expect(page.getByRole("button", { name: "Unpin Dear order" })).toBeVisible();

  await page.goto(`/project/${data.team.id}/cohorts/new`);
  await nameBox(page).fill("Exactly five");
  await pick(page, "Event or action", "Dear order");
  await save(page);
  await counted(page, 2);
  await expect(page.getByRole("combobox", { name: "Event or action" })).toContainText("Dear order");

  // Nobody is left without the action, and the page says why.
  const cohort = page.url();
  await page.goto(`/project/${data.team.id}/actions`);
  await menuOf(page, "Dear order", "Delete action");
  await page.getByRole("alertdialog", { name: "This action is used by other resources" }).getByRole("button", { name: "Delete anyway" }).click();
  await expect(page.getByRole("link", { name: "Dear order" })).toHaveCount(0);
  await page.goto(cohort);
  const panel = page.getByRole("button", { name: "Open the panel with actions and details" });
  await expect(heading(page, "Exactly five")).toBeVisible();
  if (await panel.isVisible()) await panel.click();
  await page.getByRole("button", { name: "Calculate now" }).click();
  await expect(page.getByText(/what was deleted: action/)).toBeVisible(SOON);
  await counted(page, 0);
  await shot("cohort-warning");
});

test("the persons behind a number, and those of a query, are saved as a cohort", async ({ page, data, shot }) => {
  await shop(data);
  const keep = async (name: string) => {
    await page.getByRole("button", { name: "Save as cohort" }).click();
    const dialog = page.getByRole("dialog", { name: "Save as cohort" });
    await dialog.getByLabel("Name", { exact: true }).fill(name);
    await dialog.getByRole("button", { name: "Save cohort" }).click();
    await page.getByRole("link", { name: "Open cohort" }).click();
    await expect(heading(page, name)).toBeVisible();
  };
  const trends = {
    kind: "TrendsQuery",
    series: [{ kind: "EventsNode", event: "item added", math: "dau" }],
    dateRange: { date_from: "-30d" },
    trendsFilter: { display: "BoldNumber" },
  };
  await page.goto(address(`/project/${data.team.id}/insights/new`, trends));
  await page.getByRole("button", { name: "20", exact: true }).click();
  await expect(page.getByText("20 unique persons")).toBeVisible();
  await shot("insight-persons", { phone: false });
  // The insight itself is not saved.
  await keep("Added an item");
  await counted(page, 20);

  const sql = "SELECT DISTINCT person_id FROM events WHERE event = 'order completed'";
  await page.goto(`/project/${data.team.id}/sql?q=${encodeURIComponent(sql)}`);
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByText("10 rows")).toBeVisible();
  await shot("sql-persons", { phone: false });
  await keep("Ordered");
  await counted(page, 10);
});
