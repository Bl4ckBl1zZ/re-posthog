// Runs first, while the server has no user yet.
import { bare as test, expect } from "../fixtures.ts";

test("the first visitor sets the server up", async ({ page, shot }) => {
  const { initiated } = await (await page.request.get("/_preflight/")).json();
  test.skip(initiated, "This server has a user already, so there is no set-up. Start with an empty database.");
  await page.goto("/");
  await expect(page).toHaveURL(/\/setup$/);
  await page.getByLabel("Your name").fill("Robin");
  await page.getByLabel("E-mail").fill("robin@example.test");
  await page.getByLabel("Password", { exact: true }).fill("password");
  await page.getByLabel("Organisation").fill("Northwind");
  await page.getByLabel("First project").fill("Web shop");
  await page.getByRole("button", { name: "Create account" }).click();
  await expect(page.getByLabel("Password", { exact: true })).toHaveAttribute("aria-invalid", "true");
  await page.getByLabel("Password", { exact: true }).fill("correct horse battery staple 42");
  await page.getByRole("button", { name: "Create account" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Which products would you like to use?" })).toBeVisible();
  await page.getByRole("button", { name: /^Product analytics/ }).click();
  await page.getByRole("button", { name: "Get started" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Install" })).toBeVisible();
  const token = await page.getByText(/phc_\w{20}/).first().textContent();
  await shot("install");

  // The page notices the first event of an SDK by itself.
  await expect(page.getByText("Waiting for the first event")).toBeVisible();
  const event = { api_key: token?.match(/phc_\w+/)?.[0], event: "hello", distinct_id: "ann" };
  const answer = await page.request.post("/capture/", { data: event });
  expect(answer.status()).toBe(200);
  await expect(page.getByText("Waiting for the first event")).toHaveCount(0, { timeout: 20_000 });
});
