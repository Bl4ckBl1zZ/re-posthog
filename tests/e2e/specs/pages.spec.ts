// Every page of the menu with the data of a small shop, and once more in a project without any:
// pictures in both themes and on a phone, no errors, and nothing wider than the screen.
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

const VIEWS = [
  { name: "light", width: 1440, height: 900, colorScheme: "light" },
  { name: "dark", width: 1440, height: 900, colorScheme: "dark" },
  { name: "phone", width: 390, height: 844, colorScheme: "light" },
] as const;

async function menu(page: Page) {
  const links = page.getByRole("navigation", { name: "Main" }).getByRole("link");
  await expect(links.first()).toBeVisible();
  return links.evaluateAll((all) => all.map((one) => new URL((one as HTMLAnchorElement).href).pathname));
}

for (const filled of [true, false]) {
  test(`all pages ${filled ? "with data" : "of an empty project"}`, async ({ page, data, shot }) => {
    test.setTimeout(240_000);
    if (filled) await data.shop();
    const problems: string[] = [];
    let where = "";
    page.on("pageerror", (error) => problems.push(`${where}: ${error}`));
    page.on("console", (message) => message.type() === "error" && problems.push(`${where}: ${message.text()}`));
    page.on("response", (answer) => {
      if (answer.status() >= 400) problems.push(`${where}: ${answer.status()} ${answer.request().method()} ${new URL(answer.url()).pathname}`);
    });
    await page.goto(`/project/${data.team.id}/settings`);
    const paths = await menu(page);
    expect(paths.length).toBeGreaterThan(8);
    for (const path of paths) {
      where = path.replace(/^\/project\/\d+\//, "");
      for (const { name, colorScheme, ...size } of VIEWS) {
        await page.setViewportSize(size);
        await page.emulateMedia({ colorScheme });
        await page.goto(path);
        await expect(page.getByRole("heading", { level: 1 }).first()).toBeVisible();
        // Live pages never fall silent.
        await page.waitForLoadState("networkidle", { timeout: 3000 }).catch(() => undefined);
        const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
        if (wide > 0) problems.push(`${where}: ${wide} px too wide (${name})`);
        await shot(`page-${filled ? "" : "empty-"}${where.replaceAll("/", "_")}-${name}`, { sizes: false });
      }
    }
    expect(problems).toEqual([]);
  });
}
