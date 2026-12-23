// Persons, groups, annotations and definitions on the real server.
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
