// Surveys as visitors of a website see them: the real posthog-js, loaded from the server, on a
// page of another origin. Then what the people who asked see: the results.
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import type { Browser, Page } from "@playwright/test";
import { type Data, expect, test as base } from "../fixtures.ts";

type Survey = { id: string; name: string; current_iteration: number | null };

interface Visitor {
  page: Page;
  open: (path: string) => Promise<void>;
  /** Calls a function of posthog-js. */
  call: (method: string, ...args: unknown[]) => Promise<void>;
  leave: () => Promise<void>;
}

interface Shop {
  ask: <Answer>(method: string, path: string, body?: unknown) => Promise<Answer>;
  /** Makes a survey and starts it. */
  launch: (survey: Record<string, unknown>) => Promise<Survey>;
  /** A new browser. With an id, somebody who has signed in to the shop. */
  visitor: (options?: { id?: string; person?: object; locale?: string }) => Promise<Visitor>;
}

const popup = (page: Page, survey: Survey) => page.locator(`.PostHogSurvey-${survey.id}`);
const QUESTION = { type: "open", question: "What is missing?" };
/** The SDK looks once a second whether a survey fits. */
const LONG_ENOUGH = 4000;

async function isNotShown(page: Page, survey: Survey, question = QUESTION.question) {
  await page.waitForTimeout(LONG_ENOUGH);
  await expect(popup(page, survey).getByText(question)).toHaveCount(0);
}

async function answer(page: Page, survey: Survey, text: string) {
  const form = popup(page, survey);
  await form.getByRole("textbox").fill(text);
  await form.getByRole("button", { name: "Submit" }).click();
  await expect(form.getByText("Thank you for your feedback!")).toBeVisible();
}

function client(data: Data) {
  return async <Answer,>(method: string, path: string, body?: unknown): Promise<Answer> => {
    const answer = await fetch(`${data.api.url}/api/${path}`, {
      method,
      headers: { authorization: `Bearer ${data.accounts.apiKey}`, "content-type": "application/json" },
      ...(body !== undefined && { body: JSON.stringify(body) }),
    });
    if (!answer.ok) throw new Error(`${method} ${path} answered ${answer.status}: ${await answer.text()}`);
    return (await answer.json()) as Answer;
  };
}

async function visit(browser: Browser, site: string, options: { id?: string; person?: object; locale?: string }): Promise<Visitor> {
  const context = await browser.newContext({ locale: options.locale ?? "en-GB" });
  const page = await context.newPage();
  const problems: string[] = [];
  page.on("pageerror", (error) => problems.push(String(error)));
  return {
    page,
    open: async (path) => {
      await page.goto(site + path);
      await page.waitForFunction("window.loaded === true");
      if (options.id !== undefined) {
        await page.evaluate(([id, person]) => (window as any).posthog.identify(id, person), [options.id, options.person ?? {}] as const);
      }
    },
    call: (method, ...args) => page.evaluate(([method, args]) => void (window as any).posthog[method](...args), [method, args] as const),
    leave: async () => {
      expect(problems).toEqual([]);
      await context.close();
    },
  };
}

const test = base.extend<{ shop: Shop }>({
  shop: async ({ browser, baseURL, data }, use) => {
    const config = JSON.stringify({ api_host: baseURL, opt_out_useragent_filter: true, capture_pageview: false });
    const server = createServer((_, response) => {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(`<!doctype html><html><head><title>Shop</title><script src="${baseURL}/static/array.js" crossorigin="anonymous"></script>
        <script>posthog.init(${JSON.stringify(data.team.token)}, {...${config}, loaded: () => { window.loaded = true }})</script></head>
        <body><h1>Shop</h1><button id="buy">Buy now</button><button id="feedback">Your opinion</button></body></html>`);
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const site = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const ask = client(data);
    await ask("PATCH", `environments/${data.team.id}/`, { settings: { surveys_opt_in: true } });
    const visitors: Visitor[] = [];
    await use({
      ask,
      launch: async (survey) => {
        const { id } = await ask<Survey>("POST", `projects/${data.team.id}/surveys/`, { type: "popover", questions: [QUESTION], ...survey });
        const launched = await ask<Survey>("POST", `projects/${data.team.id}/surveys/${id}/launch/`);
        // Websites never get those on a page of their own.
        if (survey.type === "external_survey") return launched;
        // Settings of a project are remembered for some seconds.
        await expect(async () => {
          const { surveys } = (await (await fetch(`${baseURL}/array/${data.team.token}/config`)).json()) as { surveys: Survey[] | false };
          expect(surveys && surveys.map((one) => one.id)).toContain(id);
        }).toPass({ timeout: 20_000 });
        return launched;
      },
      visitor: async (options = {}) => {
        const visitor = await visit(browser, site, options);
        visitors.push(visitor);
        return visitor;
      },
    });
    for (const { page, leave } of visitors) if (!page.isClosed()) await leave();
    server.closeAllConnections();
    server.close();
  },
});

/** Waits until queries show so many events of a survey. */
async function stored(data: Data, survey: Survey, event: string, count: number) {
  let found: Record<string, unknown>[] = [];
  await expect(async () => {
    const events = await data.api.events(data.team);
    found = events.filter((one) => one.event === event && one.properties.$survey_id === survey.id).map((one) => one.properties);
    expect(found).toHaveLength(count);
  }).toPass({ timeout: 20_000 });
  return found;
}

test("every type of question, branches, a survey that somebody leaves, and the results", async ({ page, data, shop, shot }) => {
  test.setTimeout(120_000);
  const survey = await shop.launch({
    name: "All questions",
    enable_partial_responses: true,
    conditions: { url: "/pricing", urlMatchType: "icontains" },
    questions: [
      {
        type: "rating", question: "Would you recommend us?", display: "number", scale: 10, isNpsQuestion: true,
        lowerBoundLabel: "No", upperBoundLabel: "Yes",
        branching: { type: "response_based", responseValues: { promoters: 2, detractors: 1 } },
      },
      { type: "open", question: "What went wrong?" },
      { type: "single_choice", question: "How did you find us?", choices: ["Search", "Friends", "Other"], hasOpenChoice: true },
      { type: "multiple_choice", question: "What do you use?", choices: ["Web", "Phone", "Tablet"] },
      { type: "rating", question: "How was it?", display: "emoji", scale: 5, lowerBoundLabel: "Bad", upperBoundLabel: "Good" },
      { type: "link", question: "Talk to us?", buttonText: "Book a call", link: "https://calendar.example.test/" },
    ],
  });

  const happy = await shop.visitor();
  await happy.open("/");
  await isNotShown(happy.page, survey, "Would you recommend us?");
  await happy.open("/pricing");
  const form = popup(happy.page, survey);
  const submit = form.getByRole("button", { name: "Submit" });
  await expect(form.getByText("Would you recommend us?")).toBeVisible();
  await form.getByRole("button", { name: "Rate 10", exact: true }).click();
  await submit.click();
  // Promoters are not asked what went wrong.
  await expect(form.getByText("How did you find us?")).toBeVisible();
  await form.getByRole("textbox").fill("On a train");
  await submit.click();
  await expect(form.getByText("What do you use?")).toBeVisible();
  await form.getByText("Web", { exact: true }).click();
  await form.getByText("Tablet", { exact: true }).click();
  await submit.click();
  await form.getByRole("button", { name: "Rate 4", exact: true }).click();
  await submit.click();
  await happy.page.context().route("https://calendar.example.test/**", (route) => route.fulfill({ body: "calendar" }));
  await form.getByRole("button", { name: "Book a call" }).click();
  await expect(form.getByText("Thank you for your feedback!")).toBeVisible();
  await happy.open("/pricing");
  await isNotShown(happy.page, survey, "Would you recommend us?");

  const angry = await shop.visitor();
  await angry.open("/pricing");
  const second = popup(angry.page, survey);
  await second.getByRole("button", { name: "Rate 3", exact: true }).click();
  await second.getByRole("button", { name: "Submit" }).click();
  await expect(second.getByText("What went wrong?")).toBeVisible();
  await second.getByRole("button", { name: "Close survey" }).click();
  await angry.open("/pricing");
  await isNotShown(angry.page, survey, "Would you recommend us?");

  const busy = await shop.visitor();
  await busy.open("/pricing");
  await popup(busy.page, survey).getByRole("button", { name: "Close survey" }).click();
  await stored(data, survey, "survey shown", 3);
  await stored(data, survey, "survey dismissed", 2);
  // One for each step: five of the first visitor and one of the second.
  await stored(data, survey, "survey sent", 6);

  await page.goto(`/project/${data.team.id}/surveys/${survey.id}`);
  const tile = (name: string) => page.locator("dl > div").filter({ has: page.getByText(name, { exact: true }) }).locator("dd").first();
  await expect(tile("Shown")).toHaveText("3");
  await expect(tile("Responses")).toHaveText("2");
  await expect(tile("Dismissed")).toHaveText("1 (33.3%)");
  await expect(tile("Promoters (9 to 10)")).toHaveText("1 (50.0%)");
  await expect(tile("Detractors (0 to 6)")).toHaveText("1 (50.0%)");
  await expect(page.locator("dl").filter({ hasText: /Net promoter score/ }).locator("dd")).toHaveText("0");
  await shot("survey-results");
  await page.getByRole("tab", { name: "Responses" }).click();
  const row = page.getByRole("row").filter({ hasText: "On a train" });
  await expect(row).toContainText("Web, Tablet");
  await expect(row).toContainText("4");
  await expect(page.getByRole("row").filter({ hasText: "Not finished" })).toHaveCount(1);
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export responses" }).click();
  expect((await download).suggestedFilename()).toBe(`survey-${survey.id}.csv`);
});

test("after an event, an action, and only for the right people", async ({ data, shop }) => {
  test.setTimeout(120_000);
  const project = `projects/${data.team.id}`;
  const action = await shop.ask<{ id: number }>("POST", `${project}/actions/`, {
    name: "Clicked buy",
    steps: [{ event: "$autocapture", selector: "#buy" }],
  });
  const pro = { key: "plan", value: ["pro"], operator: "exact", type: "person" };
  const flag = await shop.ask<{ id: number }>("POST", `${project}/feature_flags/`, {
    key: "beta", active: true, filters: { groups: [{ properties: [pro], rollout_percentage: 100 }] },
  });
  const at = (url: string) => ({ url, urlMatchType: "icontains" });
  const byEvent = await shop.launch({ name: "Event", conditions: { ...at("/one"), events: { values: [{ name: "paid" }] } } });
  const byAction = await shop.launch({ name: "Action", conditions: { ...at("/two"), actions: { values: [{ id: action.id }] } } });
  const byFlag = await shop.launch({ name: "Flag", conditions: at("/three"), linked_flag_id: flag.id });
  const byPerson = await shop.launch({
    name: "Person", conditions: at("/four"), targeting_flag_filters: { groups: [{ properties: [pro], rollout_percentage: 100 }] },
  });
  const rested = await shop.launch({ name: "Rested", conditions: { ...at("/five"), seenSurveyWaitPeriodInDays: 7 } });

  const ann = await shop.visitor({ id: "ann", person: { plan: "pro" } });
  await ann.open("/one");
  await isNotShown(ann.page, byEvent);
  await ann.call("capture", "paid");
  await expect(popup(ann.page, byEvent).getByText(QUESTION.question)).toBeVisible();
  await answer(ann.page, byEvent, "Nothing");
  await ann.open("/two");
  await isNotShown(ann.page, byAction);
  await ann.page.click("#buy");
  await expect(popup(ann.page, byAction).getByText(QUESTION.question)).toBeVisible();
  await ann.open("/three");
  await expect(popup(ann.page, byFlag).getByText(QUESTION.question)).toBeVisible();
  await ann.open("/four");
  await expect(popup(ann.page, byPerson).getByText(QUESTION.question)).toBeVisible();
  // She saw others just now.
  await ann.open("/five");
  await isNotShown(ann.page, rested);

  const bob = await shop.visitor({ id: "bob", person: { plan: "free" } });
  for (const [path, survey] of [["/three", byFlag], ["/four", byPerson]] as const) {
    await bob.open(path);
    await isNotShown(bob.page, survey);
  }
  await bob.open("/five");
  await expect(popup(bob.page, rested).getByText(QUESTION.question)).toBeVisible();

  // On another device, only the server knows that she has answered.
  await stored(data, byEvent, "survey sent", 1);
  const elsewhere = await shop.visitor({ id: "ann", person: { plan: "pro" } });
  await elsewhere.open("/one");
  await elsewhere.call("capture", "paid");
  await isNotShown(elsewhere.page, byEvent);
});

test("again after some days, every time, and never after it stops", async ({ data, shop }) => {
  test.setTimeout(120_000);
  const project = `projects/${data.team.id}/surveys`;
  const repeated = await shop.launch({
    name: "Repeated", conditions: { url: "/one", urlMatchType: "icontains" },
    schedule: "recurring", iteration_count: 3, iteration_frequency_days: 10,
  });
  const always = await shop.launch({ name: "Always", conditions: { url: "/two", urlMatchType: "icontains" }, schedule: "always" });
  const ann = await shop.visitor({ id: "ann" });
  await ann.open("/one");
  await answer(ann.page, repeated, "First");
  await stored(data, repeated, "survey sent", 1);
  await ann.open("/one");
  await isNotShown(ann.page, repeated);
  await ann.open("/two");
  await answer(ann.page, always, "One");
  await ann.open("/two");
  await expect(popup(ann.page, always).getByText(QUESTION.question)).toBeVisible();

  // Eleven days later. A change calculates the repeats at once, which else happens every two minutes.
  await data.sql(`UPDATE surveys SET start_date = start_date - interval '11 days' WHERE id = '${repeated.id}';`);
  const later = await shop.ask<Survey>("PATCH", `${project}/${repeated.id}/`, { description: "Later" });
  expect(later.current_iteration).toBe(2);
  const back = await shop.visitor({ id: "ann" });
  await back.open("/one");
  await answer(back.page, repeated, "Second");
  const sent = await stored(data, repeated, "survey sent", 2);
  expect(sent.map((one) => one.$survey_iteration).sort()).toEqual([1, 2]);

  await shop.ask("POST", `${project}/${always.id}/stop/`);
  const late = await shop.visitor();
  await late.open("/two");
  await isNotShown(late.page, always);
});

test("the feedback button, an element of the page, and a translation", async ({ data, shop }) => {
  const at = (url: string) => ({ url, urlMatchType: "icontains" });
  const tab = await shop.launch({
    name: "Tab", type: "widget", schedule: "always", conditions: at("/one"),
    appearance: { widgetType: "tab", widgetLabel: "Feedback", widgetColor: "#000000" },
  });
  const element = await shop.launch({
    name: "Element", type: "widget", schedule: "always", conditions: at("/two"),
    appearance: { widgetType: "selector", widgetSelector: "#feedback" },
  });
  const spanish = await shop.launch({
    name: "Spanish", conditions: at("/three"),
    questions: [{ ...QUESTION, translations: { es: { question: "¿Qué falta?" } } }],
  });
  const visitor = await shop.visitor();
  await visitor.open("/one");
  await isNotShown(visitor.page, tab);
  await visitor.page.getByText("Feedback", { exact: true }).click();
  await answer(visitor.page, tab, "A dark theme");
  await visitor.open("/two");
  await isNotShown(visitor.page, element);
  await visitor.page.click("#feedback");
  await answer(visitor.page, element, "More colours");
  await stored(data, tab, "survey sent", 1);
  await stored(data, element, "survey sent", 1);

  const ana = await shop.visitor({ locale: "es-ES" });
  await ana.open("/three");
  await expect(popup(ana.page, spanish).getByText("¿Qué falta?")).toBeVisible();
});

test("in the API mode, the page shows the survey itself", async ({ data, shop }) => {
  const survey = await shop.launch({ name: "Own look", type: "api" });
  const visitor = await shop.visitor();
  await visitor.open("/");
  await isNotShown(visitor.page, survey);
  const question = await visitor.page.evaluate(async (id) => {
    const posthog = (window as any).posthog;
    const surveys = await new Promise<any[]>((resolve) => posthog.getActiveMatchingSurveys(resolve, true));
    const survey = surveys.find((one) => one.id === id);
    posthog.capture("survey shown", { $survey_id: id });
    posthog.capture("survey sent", { $survey_id: id, [`$survey_response_${survey.questions[0].id}`]: "By hand" });
    return survey.questions[0].question as string;
  }, survey.id);
  expect(question).toBe(QUESTION.question);
  await stored(data, survey, "survey sent", 1);
  const { results } = await shop.ask<{ results: { answers: { answer: string }[] }[] }>(
    "GET", `projects/${data.team.id}/surveys/${survey.id}/responses/`,
  );
  expect(results.map(({ answers }) => answers.map(({ answer }) => answer))).toEqual([["By hand"]]);
});

test("a survey on a page of its own, for anybody with the link", async ({ browser, baseURL, data, shop, shot, page }) => {
  const survey = await shop.launch({
    name: "Public <b>page</b>", type: "external_survey",
    questions: [QUESTION, { type: "rating", question: "How was it?", display: "number", scale: 5, lowerBoundLabel: "Bad", upperBoundLabel: "Good" }],
  });
  // Browsers of tests count as bots, and only the page decides about its settings.
  const context = await browser.newContext({
    userAgent: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
  });
  await context.addInitScript(() => {
    Object.defineProperty(navigator, "webdriver", { get: () => false });
    Object.defineProperty(navigator, "userAgentData", { get: () => undefined });
  });
  const visitor = await context.newPage();
  const problems: string[] = [];
  visitor.on("pageerror", (error) => problems.push(String(error)));
  await visitor.goto(`${baseURL}/external_surveys/${survey.id}?distinct_id=ann&campaign=spring`);
  await expect(visitor).toHaveTitle("Public <b>page</b>");
  await expect(visitor.getByText(QUESTION.question)).toBeVisible();
  // The sandbox: a script in a survey could not use the session of somebody who is signed in.
  expect(await visitor.evaluate("origin")).toBe("null");
  await visitor.screenshot({ path: test.info().outputPath("hosted.png") });
  await visitor.getByRole("textbox").fill("A dark theme");
  await visitor.getByRole("button", { name: "Submit" }).click();
  await visitor.getByRole("button", { name: "Rate 4", exact: true }).click();
  await visitor.getByRole("button", { name: "Submit" }).click();
  await expect(visitor.getByText("Thank you for your feedback!")).toBeVisible();
  const sent = await stored(data, survey, "survey sent", 1);
  expect(sent[0]).toMatchObject({ campaign: "spring" });
  expect(problems).toEqual([]);

  await shop.ask("POST", `projects/${data.team.id}/surveys/${survey.id}/stop/`);
  // The page is remembered for a moment.
  await expect(async () => {
    const answer = await visitor.goto(`${baseURL}/external_surveys/${survey.id}?again=${Date.now()}`);
    expect(answer?.status()).toBe(404);
  }).toPass({ timeout: 40_000 });
  await expect(visitor.getByText("This survey is not open")).toBeVisible();
  await context.close();
  await page.goto(`/project/${data.team.id}/surveys/${survey.id}`);
  // Who opens it now would only see that it is not open, so the link is there again after a restart.
  await expect(page.getByRole("button", { name: "Resume" })).toBeVisible();
  await expect(page.getByText(`/external_surveys/${survey.id}`)).toHaveCount(0);
  await shop.ask("PATCH", `projects/${data.team.id}/surveys/${survey.id}/`, { end_date: null });
  await page.reload();
  await expect(page.getByText(`/external_surveys/${survey.id}`)).toBeVisible();
  await shot("survey-public-link");
});
