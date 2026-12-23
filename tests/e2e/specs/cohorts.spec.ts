// Cohorts and actions, with members that the real server found.
import type { Page } from "@playwright/test";
import type { Data } from "../fixtures.ts";
import { expect, test } from "../watched.ts";

const heading = (page: Page, name: string) => page.getByRole("heading", { level: 1, name, exact: true });
const persons = (page: Page) => page.getByRole("table", { name: "Persons" });
/** The job of a calculation runs a moment later. */
const SOON = { timeout: 30_000 };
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
  await page.getByRole("link", { name: "New cohort" }).click();
  await page.getByLabel("Name").fill("Buyers");
  await pick(page, "Event or action", "order completed");
  await page.getByRole("button", { name: "Create cohort" }).click();
  await expect(heading(page, "Buyers")).toBeVisible();
  // Every fourth of 40 shoppers.
  await expect(page.getByText("10 persons")).toBeVisible(SOON);
  await expect(persons(page).getByRole("row")).toHaveCount(11);
  await expect(persons(page).getByText("Shopper 36")).toBeVisible();
  await shot("cohort");

  await page.getByRole("combobox", { name: "People who", exact: true }).click();
  await page.getByRole("option", { name: "did not do", exact: true }).click();
  await page.getByRole("button", { name: "Add criterion" }).click();
  await page.getByRole("combobox", { name: "People who", exact: true }).nth(1).click();
  await page.getByRole("option", { name: "have a property", exact: true }).click();
  await pick(page, "Property", "plan");
  await page.getByRole("combobox", { name: "Value" }).fill("free");
  await page.getByRole("option", { name: "free", exact: true }).click();
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByText("30 persons")).toBeVisible(SOON);
  // Both calculations, the newest first.
  const past = page.getByRole("table", { name: "Last calculations" }).getByRole("row");
  await expect(past.nth(1).getByRole("cell", { name: "30", exact: true })).toBeVisible();
  await expect(past.nth(2).getByRole("cell", { name: "10", exact: true })).toBeVisible();
  await page.reload();
  await expect(page.getByText("30 persons")).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Property", exact: true })).toContainText("plan");
});

test("a list of persons is uploaded, changed, used and deleted", async ({ page, data, expected, shot }) => {
  await shop(data, 4);
  await page.goto(`/project/${data.team.id}/cohorts/new?type=static`);
  await page.getByLabel("Name").fill("Testers");
  const buffer = Buffer.from("name,distinct_id\nA,shopper-0\nB,shopper-1\nC,nobody\n");
  await page.getByLabel("CSV file").setInputFiles({ name: "list.csv", mimeType: "text/csv", buffer });
  await page.getByRole("button", { name: "Create cohort" }).click();
  await expect(page.getByText(/1 of the 3 IDs/)).toBeVisible();
  await expect(persons(page).getByText("Shopper 1")).toBeVisible();
  await shot("cohort-static");
  await page.getByRole("button", { name: "Remove Shopper 1" }).click();
  await expect(persons(page).getByText("Shopper 1")).toHaveCount(0);
  await expect(page.getByText(/1 person(?!s)/)).toBeVisible(SOON);

  // Another cohort uses it, so it cannot be deleted.
  await page.goto(`/project/${data.team.id}/cohorts/new`);
  await page.getByLabel("Name").fill("Others");
  await page.getByRole("combobox", { name: "People who", exact: true }).click();
  await page.getByRole("option", { name: "are not in a cohort" }).click();
  await pick(page, "Cohort", "Testers");
  await page.getByRole("button", { name: "Create cohort" }).click();
  await expect(page.getByText("3 persons")).toBeVisible(SOON);
  await page.getByRole("link", { name: "Cohorts" }).first().click();
  const remove = async (name: string) => {
    await page.getByRole("button", { name: `More for ${name}` }).click();
    await page.getByRole("menuitem", { name: "Delete" }).click();
    await page.getByRole("button", { name: "Delete cohort" }).click();
  };
  expected.add(400);
  await remove("Testers");
  await expect(page.getByText("The cohort is used by cohorts 'Others'.")).toBeVisible();
  await page.getByRole("button", { name: "Cancel" }).click();
  await remove("Others");
  await expect(page.getByRole("link", { name: "Others" })).toHaveCount(0);
  await remove("Testers");
  await expect(page.getByText("No cohorts yet")).toBeVisible();
});

test("an action is made and used in a cohort", async ({ page, data, shot }) => {
  await shop(data);
  await page.goto(`/project/${data.team.id}/actions/new`);
  await page.getByLabel("Name").fill("Dear order");
  await pick(page, "Event", "order completed");
  await page.getByRole("button", { name: "Add filter" }).click();
  await page.keyboard.type("total");
  await page.getByRole("option", { name: "total", exact: true }).click();
  await page.getByRole("combobox", { name: "Value" }).fill("5");
  await page.getByRole("option").filter({ hasText: /^5/ }).first().click();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Show events" }).click();
  // Of shoppers 0 and 20: the total is 5 plus the last digit.
  await expect(page.getByText("2 events match.")).toBeVisible();
  await expect(page.getByRole("table", { name: "Matching events" }).getByText("shopper-20")).toBeVisible();
  await shot("action");
  await page.getByRole("button", { name: "Create action" }).click();
  await expect(heading(page, "Dear order")).toBeVisible();
  await page.getByRole("button", { name: "Pin" }).click();
  await expect(page.getByRole("button", { name: "Unpin" })).toBeVisible();
  await page.goto(`/project/${data.team.id}/actions`);
  await expect(page.getByText("Pinned")).toBeVisible();

  await page.goto(`/project/${data.team.id}/cohorts/new`);
  await page.getByLabel("Name").fill("Exactly five");
  await pick(page, "Event or action", "Dear order");
  await page.getByRole("button", { name: "Create cohort" }).click();
  await expect(page.getByText("2 persons")).toBeVisible(SOON);
  await expect(page.getByText("Dear order")).toBeVisible();

  // Nobody is left without the action, and the page says why.
  const cohort = page.url();
  await page.goto(`/project/${data.team.id}/actions`);
  await page.getByRole("button", { name: "More for Dear order" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Delete action" }).click();
  await expect(page.getByRole("link", { name: "Dear order" })).toHaveCount(0);
  await page.goto(cohort);
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Calculate now" }).click();
  await expect(page.getByText(/what was deleted: action/)).toBeVisible(SOON);
  await expect(page.getByText("0 persons")).toBeVisible();
  await shot("cohort-warning");
});

test("the persons behind a number, and those of a query, are saved as a cohort", async ({ page, data, shot }) => {
  await shop(data);
  const save = async (name: string, isUnsaved = false) => {
    await page.getByRole("button", { name: "Save as cohort" }).click();
    const dialog = page.getByRole("dialog", { name: "Save as cohort" });
    await dialog.getByLabel("Name").fill(name);
    await dialog.getByRole("button", { name: "Save cohort" }).click();
    await page.getByRole("link", { name: "Open cohort" }).click();
    if (isUnsaved) await page.getByRole("button", { name: "Leave without saving" }).click();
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
  await expect(page.getByText("20 persons")).toBeVisible();
  await shot("insight-persons", { phone: false });
  // The insight itself is not saved.
  await save("Added an item", true);
  await expect(page.getByText("20 persons")).toBeVisible(SOON);

  const sql = "SELECT DISTINCT person_id FROM events WHERE event = 'order completed'";
  await page.goto(`/project/${data.team.id}/sql?q=${encodeURIComponent(sql)}`);
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByText("10 rows")).toBeVisible();
  await shot("sql-persons", { phone: false });
  await save("Ordered");
  await expect(page.getByText("10 persons")).toBeVisible(SOON);
});
