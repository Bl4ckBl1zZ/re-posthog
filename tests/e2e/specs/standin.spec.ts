// Proves the fixtures on the stand-in server. Feature tests are written the same way.
import { expect, test } from "../fixtures.ts";

test.describe("@standin", () => {
  test("a signed-in user sees seeded data", async ({ page, data, shot }) => {
    const stored = await data.shop();
    const orders = stored.filter((event) => event.event === "order completed").length;
    expect(orders).toBeGreaterThan(10);
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Events" })).toBeVisible();
    await expect(page.getByRole("row", { name: `order completed ${orders}` })).toBeVisible();
    await shot("events");
  });

  test("tests do not see each other's data", async ({ page, data }) => {
    await data.capture([{ event: "only mine", distinct_id: "ann" }]);
    await page.goto("/");
    await expect(page.getByRole("row")).toHaveText(["EventCount", "only mine1"]);
  });

  test.describe("visitors", () => {
    test.use({ signedIn: false });

    test("sign in with the form", async ({ page, data, shot }) => {
      await page.goto("/");
      await expect(page).toHaveURL(/signin/);
      await page.getByLabel("Email").fill(data.accounts.email);
      await page.getByLabel("Password").fill("wrong");
      await page.getByRole("button", { name: "Sign in" }).click();
      await expect(page.getByRole("alert")).toHaveText("Wrong email or password.");
      await shot("sign-in");
      await page.getByLabel("Password").fill(data.accounts.password);
      await page.getByRole("button", { name: "Sign in" }).click();
      await expect(page.getByRole("heading", { name: "Events" })).toBeVisible();
    });
  });
});
