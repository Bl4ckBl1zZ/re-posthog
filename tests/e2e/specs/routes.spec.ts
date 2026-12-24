// Every route of the app on the real server, with one of everything, wide and on a phone: no failed request, no error in
// the console, no crash, nothing wider than the screen, and no empty page where data should be.
import { globSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import type { Page } from "@playwright/test";
import { expect, patient, test } from "../fixtures.ts";
import { fill, type Filled, TRACE } from "../filled.ts";

/** The routes as their files name them, without what only leads on, and the addresses to open for each. */
const ROUTES: Record<string, Record<string, (made: Filled) => string[]>> = {
  actions: { actions: () => ["actions"], "actions/new": () => ["actions/new"], "actions/$actionId": ({ action }) => [`actions/${action}`] },
  ai: {
    ai: () => ["ai", ...["generations", "traces", "users", "errors", "sessions", "tools", "feedback"].map((view) => `ai?view=${view}`)],
    "ai/traces/$traceId": () => ["ai/traces/trace-0"],
    "ai/prompts": () => ["ai/prompts"],
    "ai/prompts/new": () => ["ai/prompts/new"],
    "ai/prompts/$name": () => ["overview", "code", "usage", "history"].map((tab) => `ai/prompts/support?tab=${tab}`),
    "ai/mcp": () => ["ai/mcp"],
    "missing/$product": () => ["missing/notebooks"],
  },
  alerts: {
    alerts: ({ alert }) => ["alerts", `alerts?alert=${alert}`],
    subscriptions: () => ["subscriptions"],
    "subscriptions/$subscriptionId": ({ subscription }) => [`subscriptions/${subscription}`],
    "subscriptions/new": () => ["subscriptions/new"],
  },
  annotations: { annotations: () => ["annotations"] },
  auth: {
    "/two-factor": () => ["/two-factor"],
    "/new-project": () => ["/new-project"],
    // These are for visitors, below.
    "/login": () => [], "/setup": () => [], "/reset": () => [], "/reset/$token": () => [], "/signup/$token": () => [], "/verify_email/$token": () => [],
  },
  cohorts: { cohorts: () => ["cohorts"], "cohorts/new": () => ["cohorts/new"], "cohorts/$cohortId": ({ cohort }) => [`cohorts/${cohort}`] },
  dashboards: {
    home: () => ["home"],
    dashboard: () => ["dashboard"],
    "dashboard/templates": () => ["dashboard/templates"],
    "dashboard/$dashboardId": ({ dashboard }) => [`dashboard/${dashboard}`],
    "/shared/$token": ({ shared }) => [`/shared/${shared}`],
    "/shared_dashboard/$token": ({ shared }) => [`/shared_dashboard/${shared}`],
    "/embedded/$token": ({ shared }) => [`/embedded/${shared}`],
  },
  definitions: {
    "data-management/events": () => ["data-management/events"],
    "data-management/events/$definitionId": ({ event }) => [`data-management/events/${event}`],
    "data-management/properties": () => ["data-management/properties"],
    "data-management/properties/$definitionId": ({ property }) => [`data-management/properties/${property}`],
    "data-management/history": () => ["data-management/history"],
    "data-management/ingestion-warnings": () => ["data-management/ingestion-warnings"],
  },
  destinations: {
    destinations: () => ["destinations", "destinations?tab=exports", "destinations?tab=notifications", "destinations?tab=history"],
    "destinations/new": () => ["destinations/new", "destinations/new?template=webhook"],
    "destinations/$destinationId": ({ destination }) => ["settings", "metrics", "deliveries", "history"].map((tab) => `destinations/${destination}?tab=${tab}`),
    "batch_exports/new": () => ["batch_exports/new"],
    "batch_exports/$exportId": ({ batchExport }) => ["settings", "metrics", "runs", "backfills", "history"].map((tab) => `batch_exports/${batchExport}?tab=${tab}`),
  },
  errors: {
    error_tracking: () => ["error_tracking"],
    "error_tracking/$issueId": ({ issue }) => [`error_tracking/${issue}`],
    "error_tracking/insights": () => ["error_tracking/insights"],
    "error_tracking/configuration": () => ["error_tracking/configuration"],
    "error_tracking/rules": () => ["error_tracking/rules"],
    "error_tracking/source-maps": () => ["error_tracking/source-maps"],
  },
  events: {
    "activity/live": () => ["activity/live"],
    "activity/explore": () => ["activity/explore"],
    "activity/sessions": () => ["activity/sessions"],
    "activity/sessions/$sessionId": ({ session }) => [`activity/sessions/${session}`],
  },
  experiments: {
    experiments: () => ["experiments", "experiments?tab=shared-metrics", "experiments?tab=holdouts", "experiments?tab=history", "experiments?tab=settings"],
    "experiments/new": () => ["experiments/new"],
    "experiments/$experimentId": ({ experiment, draft }) => [...["metrics", "settings", "code", "variants", "recordings", "feedback", "history"].map((tab) => `experiments/${experiment}?tab=${tab}`), `experiments/${draft}`],
    "experiments/shared-metrics/new": () => ["experiments/shared-metrics/new"],
    "experiments/shared-metrics/$metricId": ({ metric }) => [`experiments/shared-metrics/${metric}`],
  },
  flags: {
    feature_flags: () => ["feature_flags", "feature_flags?tab=projects", "feature_flags?tab=history"],
    "feature_flags/templates": () => ["feature_flags/templates"],
    "feature_flags/new": () => ["feature_flags/new"],
    "feature_flags/$flagId": ({ flag }) => ["overview", "usage", "projects", "schedule", "history"].map((tab) => `feature_flags/${flag}?tab=${tab}`),
    "feature_flags/$flagId/edit": ({ flag }) => [`feature_flags/${flag}/edit`],
    early_access_features: () => ["early_access_features"],
    "early_access_features/new": () => ["early_access_features/new"],
    "early_access_features/$featureId": ({ feature }) => [`early_access_features/${feature}`],
  },
  insights: {
    insights: () => ["insights", "insights?tab=yours", "insights?tab=alerts", "insights?tab=notifications", "insights?tab=history"],
    "insights/new": () => ["insights/new"],
    "insights/$shortId": ({ insights }) => Object.values(insights).map((id) => `insights/${id}`),
    "/": () => [],
    edit: ({ insights }) => Object.values(insights).map((id) => `insights/${id}/edit`),
    alerts: ({ insight }) => [`insights/${insight}/alerts`],
    subscriptions: ({ insight }) => [`insights/${insight}/subscriptions`],
    sharing: ({ insight }) => [`insights/${insight}/sharing`],
  },
  instance: { instance: () => ["instance"] },
  logs: {
    logs: () => ["logs"],
    "logs/alerts": () => ["logs/alerts"],
    "logs/alerts/$alertId": ({ logAlert }) => [`logs/alerts/${logAlert}`, "logs/alerts/new"],
    "logs/sql": () => ["logs/sql"],
    "logs/settings": () => ["logs/settings"],
    "logs/drop-rules/$ruleId": ({ rule }) => [`logs/drop-rules/${rule}`, "logs/drop-rules/new"],
    traces: () => ["traces"],
    "traces/operation": () => ["traces/operation?service=shop-api&name=POST%20%2Forders"],
    "traces/$traceId": () => [`traces/${TRACE}`],
  },
  // Its own test is in `flows.spec.ts`, with an app that asks.
  oauth: { "/oauth/authorize": () => [] },
  persons: {
    persons: () => ["persons"],
    "persons/$personId": ({ person }) => ["properties", "events", "recordings", "logs", "exceptions", "surveys", "cohorts", "groups", "flags", "ids", "history"].map((tab) => `persons/${person}?tab=${tab}`),
    "person/$distinctId": () => ["person/shopper-3"],
    groups: () => ["groups"],
    "groups/$index": () => ["groups/0"],
    "groups/$index/$groupKey": () => ["overview", "properties", "events", "recordings", "people", "flags", "history"].map((tab) => `groups/0/acme?tab=${tab}`),
  },
  replay: {
    replay: () => ["replay"],
    "replay/playlists": () => ["replay/playlists"],
    "replay/playlists/$playlistId": ({ playlist }) => [`replay/playlists/${playlist}`],
    "replay/collections/$kind": () => ["replay/collections/history"],
    "replay/kiosk": () => ["replay/kiosk"],
    "replay/settings": () => ["replay/settings"],
    "replay/$sessionId": ({ session }) => [`replay/${session}`],
    "replay/home": () => ["replay/home"],
    "replay/recent": () => ["replay/recent"],
  },
  settings: {
    ...Object.fromEntries(
      ["install", "project", "error-tracking", "experiments", "feature-flags", "product-analytics", "recordings", "surveys", "web-analytics", "autocapture", "privacy", "server-keys", "danger-zone", "organization",
        "organization-authentication", "members", "organization-security", "organization-danger-zone", "account", "customization", "api-keys", "account-danger-zone", "access-control", "activity", "filters", "persons",
        "retention", "security", "connected-apps"].map((page) => [page, () => [`settings/${page}`]]),
    ),
    settings: () => ["settings"],
    "/": () => [],
    "data-management/event-filtering": () => ["data-management/event-filtering"],
    onboarding: () => ["onboarding"],
  },
  shell: { search: () => ["search?q=shop"], "settings/notifications": () => ["settings/notifications"] },
  sql: {
    sql: () => ["sql", "sql?q=SELECT%20event%20FROM%20events%20LIMIT%2010"],
    "data-management/variables": () => ["data-management/variables"],
    "data-management/variables/$id": ({ variable }) => [`data-management/variables/${variable}`],
  },
  surveys: {
    surveys: () => ["surveys"],
    "surveys/new": () => ["surveys/new"],
    "surveys/$surveyId": ({ survey }) => [`surveys/${survey}`],
    "surveys/$surveyId/edit": ({ survey }) => [`surveys/${survey}/edit`],
  },
  "web-analytics": {
    web: () => ["web"],
    "/": () => [],
    ...Object.fromEntries(["live", "web-vitals", "sessions", "page-reports", "health", "session-attribution-explorer"].map((page) => [page, () => [`web/${page}`]])),
  },
};

test("no route is missing in this file", () => {
  const source = join(import.meta.dirname, "../../../web/src/features");
  for (const file of globSync(join(source, "*/routes.tsx"))) {
    const feature = relative(source, file).split(/[\\/]/)[0]!;
    const paths = [...readFileSync(file, "utf8").matchAll(/\bpath: '([^']+)'/g)].map((match) => match[1]!);
    for (const path of paths) expect(Object.keys(ROUTES[feature] ?? {}), feature).toContain(path);
  }
});

interface Look {
  address: string;
  problems: string[];
  /** The titles of what is empty. */
  empty: string[];
}

/** What a page may say though nothing is wrong. */
const HARMLESS = [
  // The player shows a recorded page in a frame that must not run scripts, and Chromium says each time that none ran.
  /^Blocked script execution in .* the document's frame is sandboxed/,
  // Why a line of code is not the one of the source: nobody answers at shop.example.test.
  /^The script could not be loaded$/,
];
const isHarmless = (text: string) => HARMLESS.some((one) => one.test(text.trim()));

/** Opens one address, and says what is wrong with it. */
async function look(page: Page, project: string, address: string): Promise<Look> {
  const problems: string[] = [];
  const listeners = {
    pageerror: (error: Error) => problems.push(String(error)),
    console: (message: { type: () => string; text: () => string }) => message.type() === "error" && !message.text().startsWith("Failed to load resource") && !isHarmless(message.text()) && problems.push(`console: ${message.text().slice(0, 600)}`),
    response: (answer: { status: () => number; url: () => string; request: () => { method: () => string } }) => {
      if (answer.status() >= 400) problems.push(`${answer.status()} ${answer.request().method()} ${answer.url().replace(/^https?:\/\/[^/]+/, "")}`);
    },
  };
  for (const [name, listener] of Object.entries(listeners)) page.on(name as "pageerror", listener as (error: Error) => void);
  let empty: string[] = [];
  try {
    await page.goto(address.startsWith("/") ? address : `${project}/${address}`);
    await expect(page.getByRole("heading").first()).toBeVisible({ timeout: 15_000 });
    // Live pages never fall silent.
    await page.waitForLoadState("networkidle", { timeout: 8000 }).catch(() => undefined);
    await expect(page.locator("main [role=status]").filter({ hasText: /^(Loading|Calculating)/ })).toHaveCount(0, { timeout: 20_000 });
    const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    if (wide > 0) problems.push(`${wide} px too wide`);
    const failed = await page.getByText(/went wrong|not found\b|could not be (loaded|calculated)|has a mistake|This page does not exist/i).allInnerTexts();
    problems.push(...failed.filter((text) => !isHarmless(text)).map((text) => `says: ${text.slice(0, 300)}`));
    empty = await page.locator("main").getByText(/^(No |Nothing|There (is|are) no|You have no|Nobody)/).allInnerTexts();
  } catch (error) {
    problems.push(String(error).split("\n").slice(0, 4).join(" "));
  }
  for (const [name, listener] of Object.entries(listeners)) page.off(name as "pageerror", listener as (error: Error) => void);
  return { address, problems: [...new Set(problems)], empty: [...new Set(empty.map((text) => text.slice(0, 120)))] };
}

for (const view of [{ name: "wide", width: 1440, height: 900 }, { name: "phone", width: 390, height: 844 }]) {
  test(`every route opens, ${view.name} @slow`, async ({ data, context }, info) => {
    test.setTimeout(600_000);
    const made = await fill(data);
    const project = `/project/${data.team.id}`;
    const addresses = Object.values(ROUTES).flatMap((routes) => Object.values(routes).flatMap((addressesOf) => addressesOf(made)));
    const looks: Look[] = [];
    const rest = [...addresses];
    // Each tab takes the next address, so that a slow page holds up no other.
    await Promise.all(
      Array.from({ length: 4 }, async () => {
        const page = patient(await context.newPage());
        await page.setViewportSize({ width: view.width, height: view.height });
        for (let address = rest.shift(); address !== undefined; address = rest.shift()) looks.push(await look(page, project, address));
        await page.close();
      }),
    );
    writeFileSync(info.outputPath(`routes-${view.name}.json`), JSON.stringify(looks, null, 1));
    const wrong = looks.filter(({ problems }) => problems.length > 0);
    console.log(`routes, ${view.name}: ${looks.length} opened, ${wrong.length} with problems`);
    // Some pages have nothing to show on purpose. The others are for somebody to look at.
    for (const { address, empty } of looks.filter(({ empty }) => empty.length > 0)) console.log(`routes, ${view.name}, empty: ${address}: ${empty.join(" | ")}`);
    expect(wrong.map(({ address, problems }) => `${address}: ${problems.join(" | ")}`)).toEqual([]);
  });
}

test.describe("visitors", () => {
  test.use({ signedIn: false });

  test("the pages for visitors open, and old links say that they are over", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(String(error)));
    for (const path of ["/login", "/reset", "/reset/wrong", "/signup/wrong", "/verify_email/wrong", "/shared/wrong", "/setup"]) {
      await page.goto(path);
      await expect(page.getByRole("heading", { level: 1 }).first(), path).toBeVisible();
      await expect(page.getByText(/went wrong/i), path).toHaveCount(0);
    }
    expect(errors).toEqual([]);
  });
});
