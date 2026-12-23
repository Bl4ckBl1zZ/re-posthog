import { bare as test, expect } from "../fixtures.ts";

test("the built web app starts without errors", async ({ page, shot }) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => {
    // Chrome logs the 401 that sends visitors to the sign-in page.
    if (message.type() === "error" && !message.text().startsWith("Failed to load resource")) errors.push(message.text());
  });
  await page.goto("/");
  await expect(page.locator("#root")).not.toBeEmpty();
  await shot("shell");
  expect(errors).toEqual([]);
});
