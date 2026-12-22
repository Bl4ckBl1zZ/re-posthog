import { bare as test, expect } from "../fixtures.ts";

test("the built web app starts without errors", async ({ page, shot }) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => message.type() === "error" && errors.push(message.text()));
  await page.goto("/");
  await expect(page.locator("#root")).not.toBeEmpty();
  await shot("shell");
  expect(errors).toEqual([]);
});
