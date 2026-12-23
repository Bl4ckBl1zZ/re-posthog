// The web analytics pages on the real server, with visits whose numbers are known.
import type { Page } from "@playwright/test";
import { expect, sessionId, test, type Data, type NewEvent } from "../fixtures.ts";

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

/** Three visitors this week, one of them also in the week before. */
async function visits(data: Data) {
  // Before the first event, since the server keeps settings for some seconds.
  await data.sql(`UPDATE teams SET path_cleaning_filters = '[{"regex": "/orders/\\\\d+", "alias": "/orders/<id>"}]' WHERE id = ${data.team.id};`);
  const now = Date.now();
  const google = { $referrer: "https://www.google.com/", $referring_domain: "www.google.com", $browser: "Chrome", $device_type: "Desktop", $geoip_country_code: "DE" };
  const direct = { $referrer: "$direct", $referring_domain: "$direct", $browser: "Safari", $device_type: "Mobile", $geoip_country_code: "US" };
  const first = DAY + 5 * MINUTE;
  /** How long ago each session began. */
  const starts = [9 * DAY, first, 2 * DAY, MINUTE];
  const event = (name: string, person: string, session: number, ago: number, path: string, more: object = {}): NewEvent => ({
    event: name,
    distinct_id: person,
    timestamp: new Date(now - ago),
    properties: {
      $session_id: sessionId(now - starts[session], session),
      $current_url: `https://shop.example.test${path}`,
      $host: "shop.example.test",
      $pathname: path,
      ...more,
    },
  });
  await data.capture([
    event("$pageview", "ann", 0, 9 * DAY, "/", google),
    event("$pageview", "ann", 1, first, "/", google),
    event("$web_vitals", "ann", 1, first - 1000, "/", { $web_vitals_LCP_value: 3000, $web_vitals_CLS_value: 0.02 }),
    event("$pageview", "ann", 1, first - MINUTE / 2, "/orders/17", { $prev_pageview_pathname: "/", $prev_pageview_duration: 30 }),
    event("$autocapture", "ann", 1, first - 0.8 * MINUTE, "/orders/17", { $event_type: "click", $external_click_url: "https://partner.example.org/x?a=1" }),
    event("signed up", "ann", 1, first - MINUTE, "/orders/17"),
    event("$pageview", "bob", 2, 2 * DAY, "/", { ...direct, utm_source: "newsletter", utm_medium: "email" }),
    event("$pageview", "cid", 3, MINUTE, "/orders/18", direct),
  ]);
  await data.sql(`INSERT INTO actions (project_id, name, steps) SELECT project_id, 'Signed up', '[{"event": "signed up"}]' FROM teams WHERE id = ${data.team.id};`);
}

/** Queries that the server refused, and errors of the page. */
function faultsOf(page: Page): string[] {
  const faults: string[] = [];
  page.on("pageerror", (error) => faults.push(String(error)));
  page.on("response", async (answer) => {
    if (answer.status() < 400) return;
    faults.push(`${answer.status()} ${answer.request().postData()} ${await answer.text().catch(() => "")}`);
  });
  return faults;
}

const table = (page: Page, name: string) => page.getByRole("table", { name, exact: true });
const row = (page: Page, name: string, text: string | RegExp) => table(page, name).getByRole("row", { name: text });

async function choose(page: Page, panel: string, choice: string) {
  await page.getByRole("combobox", { name: `${panel} by` }).click();
  await page.getByRole("option", { name: choice, exact: true }).click();
}

test("web analytics shows what visitors did", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  const faults = faultsOf(page);
  await visits(data);
  await page.goto(`/project/${data.team.id}/web`);
  const summary = page.getByRole("region", { name: "Summary" });
  await expect(summary.getByRole("button", { name: /^Visitors 3 up 200%/ })).toBeVisible();
  await expect(summary.getByRole("button", { name: /^Page views 4/ })).toBeVisible();
  await expect(summary.getByRole("button", { name: /^Sessions 3/ })).toBeVisible();
  await expect(summary.getByText("66.7%")).toBeVisible();
  await expect(row(page, "Pages", /^\/ .*2/)).toBeVisible();
  await expect(row(page, "Pages", /^\/orders\/<id> .*2/)).toBeVisible();
  // Tiles ask for their numbers when someone scrolls to them.
  for (const name of ["Sources", "Devices", "Geography", "Goals", "Retention", "Active hours"]) {
    await page.getByRole("heading", { name, exact: true }).scrollIntoViewIfNeeded();
  }
  for (const channel of ["Organic Search", "Email", "Direct"]) await expect(row(page, "Channels", channel)).toBeVisible();
  await expect(row(page, "Goals", /Signed up .*1.*1.*33.3%/)).toBeVisible();
  await expect(page.getByRole("heading", { name: "Retention" })).toBeVisible();
  await expect(page.getByText("Calculating…")).toHaveCount(0);
  await shot("web-overview");

  for (const [panel, name, choice, value] of [
    ["Paths", "Entry pages", "Entry pages", "/orders/<id>"],
    ["Paths", "Exit pages", "Exit pages", "/orders/<id>"],
    ["Paths", "Previous pages", "Previous pages", "/"],
    ["Paths", "Outbound clicks", "Outbound clicks", "https://partner.example.org/x"],
    ["Sources", "Referrers", "Referrers", "www.google.com"],
    ["Sources", "UTM source", "UTM source", "newsletter"],
    ["Sources", "Source / medium / campaign", "Source / medium / campaign", "newsletter / email / (none)"],
    ["Devices", "Browsers", "Browsers", "Safari"],
    ["Geography", "Cities", "Cities", "(not set), Germany"],
    ["Geography", "Countries", "Countries", "Germany"],
  ] as const) {
    await choose(page, panel, choice);
    await expect(row(page, name, value).first(), choice).toBeVisible();
  }

  // A click on a value filters all numbers, and the address keeps it.
  await table(page, "Countries").getByRole("button", { name: "Germany" }).click();
  await expect(summary.getByRole("button", { name: /^Visitors 1/ })).toBeVisible();
  await page.reload();
  await expect(summary.getByRole("button", { name: /^Visitors 1/ })).toBeVisible();

  // Every range has its own interval, and "all" its own start.
  for (const range of ["from=-24h", "from=dStart", "from=mStart", "from=-180d", "from=all", "from=-7d&compare=year", "from=-1mStart&to=-1mEnd"]) {
    await page.goto(`/project/${data.team.id}/web?${range}`);
    await expect(summary.getByText("Visitors", { exact: true }), range).toBeVisible();
    await expect(page.getByText(/could not be shown|has a mistake|query failed/i), range).toHaveCount(0);
  }
  await page.goto(`/project/${data.team.id}/web`);
  await page.getByRole("button", { name: "Conversion goal" }).click();
  await page.getByRole("option", { name: "signed up", exact: true }).first().click();
  await expect(summary.getByText("Conversion rate")).toBeVisible();
  await expect(summary.getByText("33.3%")).toBeVisible();
  expect(faults).toEqual([]);
});

test("live, web vitals and session attribution", async ({ page, data, shot }) => {
  const faults = faultsOf(page);
  await visits(data);
  await page.goto(`/project/${data.team.id}/web/live`);
  await expect(page.getByRole("link", { name: "1 online now" })).toBeVisible();
  await expect(row(page, "Pages", "/orders/18")).toBeVisible();
  await expect(row(page, "Countries", "United States")).toBeVisible();
  await shot("web-live");

  await page.getByRole("link", { name: "Web vitals" }).click();
  const paint = page.getByRole("button", { name: /Largest Contentful Paint/ });
  await expect(paint).toContainText("3s");
  await expect(paint).toContainText("Needs improvement");
  await paint.click();
  await expect(page.getByRole("listitem").filter({ hasText: "/" }).filter({ hasText: "of 1" })).toBeVisible();
  await shot("web-vitals");

  await page.getByRole("link", { name: "Session attribution" }).click();
  await expect(row(page, "Sessions by origin", /Organic Search .*www.google.com/)).toBeVisible();
  await page.getByRole("checkbox", { name: "UTM source" }).click();
  await expect(row(page, "Sessions by origin", /Email .*newsletter/)).toBeVisible();
  await shot("web-attribution");
  expect(faults).toEqual([]);
});
