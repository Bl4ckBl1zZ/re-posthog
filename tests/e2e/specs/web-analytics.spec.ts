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

/** Another list in a tile. The common ones are buttons, and the rarer ones are in menus. A narrow tile has one box for all. */
async function choose(page: Page, panel: string, choice: string) {
  const box = page.getByRole("combobox", { name: `${panel} by`, exact: true });
  const group = page.getByRole("group", { name: `${panel} by`, exact: true });
  await expect(box.or(group)).toBeVisible();
  if (await box.isVisible()) {
    await box.click();
    await page.getByRole("option", { name: choice, exact: true }).click();
    return;
  }
  const button = group.locator("button:not([aria-haspopup])").filter({ hasText: new RegExp(`^${choice}$`) });
  if ((await button.count()) > 0) return await button.click();
  await group.locator("button[aria-haspopup]").click();
  await page.getByRole("menuitemradio", { name: choice, exact: true }).click();
}

const tabs = (page: Page) => page.getByRole("navigation", { name: "Web analytics" });

test("web analytics shows what visitors did", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  const faults = faultsOf(page);
  await visits(data);
  await page.goto(`/project/${data.team.id}/web`);
  const summary = page.getByRole("region", { name: "Summary" });
  await expect(summary.getByRole("button", { name: /^Visitors 3 up ?200%/ })).toBeVisible();
  await expect(summary.getByRole("button", { name: /^Page views 4/ })).toBeVisible();
  await expect(summary.getByRole("button", { name: /^Sessions 3/ })).toBeVisible();
  await expect(summary.getByText("66.7%")).toBeVisible();
  await expect(row(page, "Paths", /^\/ .*2/)).toBeVisible();
  await expect(row(page, "Paths", /^\/orders\/<id> .*2/)).toBeVisible();
  // Tiles ask for their numbers when someone scrolls to them.
  for (const name of ["Channels", "Device types", "World map", "Goals", "Retention", "Active hours"]) {
    await page.getByRole("heading", { name, exact: true }).scrollIntoViewIfNeeded();
  }
  for (const channel of ["Organic Search", "Email", "Direct"]) await expect(row(page, "Channels", channel)).toBeVisible();
  await expect(row(page, "Goals", /Signed up .*1.*1.*33.3%/)).toBeVisible();
  await expect(page.getByRole("heading", { name: "Retention" })).toBeVisible();
  await expect(page.getByText("Calculating…")).toHaveCount(0);
  await shot("web-overview");

  for (const [panel, name, choice, value] of [
    ["Paths", "Entry paths", "Entry path", "/orders/<id>"],
    ["Paths", "End paths", "End path", "/orders/<id>"],
    ["Paths", "Previous pages", "Previous page", "/"],
    ["Paths", "Outbound link clicks", "Outbound clicks", "https://partner.example.org/x"],
    ["Sources", "Referrers", "Referring domain", "www.google.com"],
    ["Sources", "UTM sources", "UTM source", "newsletter"],
    ["Sources", "Source / medium / campaign", "UTM s/m/c", "newsletter / email / (none)"],
    ["Devices", "Browsers", "Browser", "Safari"],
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
  // Without anything in the address it would go on with the last range and filter.
  await page.goto(`/project/${data.team.id}/web?from=-7d`);
  await page.getByRole("button", { name: /^Filters/ }).click();
  await page.getByRole("combobox", { name: "Conversion goal" }).click();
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
  await expect(row(page, "Top pages", "/orders/<id>")).toBeVisible();
  await expect(page.getByRole("region", { name: "Countries" }).getByRole("listitem").filter({ hasText: "United States" })).toBeVisible();
  await shot("web-live");

  await tabs(page).getByRole("link", { name: "Web vitals" }).click();
  const paint = page.getByRole("button", { name: /Largest Contentful Paint/ });
  await expect(paint).toContainText("3s");
  await expect(paint).toContainText("Needs improvements");
  await paint.click();
  await expect(page.getByRole("region", { name: "Needs improvements" }).getByRole("button", { name: "/", exact: true })).toBeVisible();
  await shot("web-vitals");

  await page.goto(`/project/${data.team.id}/web/session-attribution-explorer`);
  await expect(row(page, "Sessions by origin", /Organic Search .*www.google.com/)).toBeVisible();
  await page.getByRole("checkbox", { name: "UTM source" }).click();
  await expect(row(page, "Sessions by origin", /Email .*newsletter/)).toBeVisible();
  await shot("web-attribution");
  expect(faults).toEqual([]);
});

test("the list of sessions has their pages and people, and opens their events", async ({ page, data, shot }) => {
  test.setTimeout(90_000);
  const faults = faultsOf(page);
  await visits(data);
  // More than fit on one page, all from the same second.
  const at = new Date(Date.now() - 3 * DAY);
  await data.capture(
    Array.from({ length: 120 }, (_, index) => ({
      event: "$pageview",
      distinct_id: `many-${index}`,
      timestamp: at,
      properties: { $session_id: sessionId(at, index), $current_url: `https://shop.example.test/many/${index}`, $browser: "Firefox" },
    })),
  );
  await page.goto(`/project/${data.team.id}/web`);
  await tabs(page).getByRole("link", { name: "Sessions", exact: true }).click();
  const first = row(page, "Sessions", /shop\.example\.test\/orders\/18/);
  await expect(first).toContainText("Direct");
  const ann = row(page, "Sessions", "Organic Search");
  await expect(ann).toContainText("shop.example.test/orders/17");
  await expect(ann).toContainText("1m");
  await expect(ann).toContainText("No");
  await expect(row(page, "Sessions", "Email")).toContainText("Yes");
  // The session of the week before is not in it.
  await expect(row(page, "Sessions", "Organic Search")).toHaveCount(1);
  await shot("web-sessions");
  await page.getByRole("button", { name: /^(Load|Show) more/ }).last().click();
  await expect(table(page, "Sessions").getByRole("row", { name: /\/many\/\d+/ })).toHaveCount(120);

  // A filter on events, from the address as everywhere in web analytics.
  const filters = JSON.stringify([{ type: "event", key: "$browser", operator: "exact", value: ["Safari"] }]);
  await page.goto(`/project/${data.team.id}/web/sessions?filters=${encodeURIComponent(filters)}`);
  await expect(row(page, "Sessions", "Email")).toBeVisible();
  await expect(table(page, "Sessions").getByRole("row")).toHaveCount(3);

  await page.goto(`/project/${data.team.id}/web/sessions?from=-7d`);
  await row(page, "Sessions", "Organic Search").getByRole("cell", { name: "No", exact: true }).click();
  await expect(page).toHaveURL(/activity\/sessions\//);
  await expect(page.getByRole("region", { name: "Events of the session" }).getByText("signed up").first()).toBeVisible();
  await expect(page.getByText("/many/")).toHaveCount(0);
  expect(faults).toEqual([]);
});
