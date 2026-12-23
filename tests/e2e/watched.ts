// The test of `fixtures.ts`, which also fails for errors in the console, which include the
// content policy, and for answers that no test expects.
import type { Page } from "@playwright/test";
import { expect, test as base } from "./fixtures.ts";

export const test = base.extend<{ expected: Set<number>; watch: (page: Page) => void }>({
  // eslint-disable-next-line no-empty-pattern
  expected: async ({}, use) => use(new Set()),
  watch: [
    async ({ page, expected }, use) => {
      const problems: string[] = [];
      const watch = (page: Page) => {
        page.on("pageerror", (error) => problems.push(String(error)));
        page.on("console", (message) => {
          if (message.type() === "error" && !message.text().startsWith("Failed to load resource")) problems.push(message.text());
        });
        page.on("response", (answer) => {
          const { pathname } = new URL(answer.url());
          if (answer.status() >= 400 && !expected.has(answer.status())) {
            problems.push(`${answer.status()} ${answer.request().method()} ${pathname}`);
          }
        });
      };
      watch(page);
      await use(watch);
      expect(problems).toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
