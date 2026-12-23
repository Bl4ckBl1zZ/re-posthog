// The browsers of crates/api/tests/whole_move/surveys.rs, before and after the move from
// PostHog: node survey-move.ts before|after <shop> <server> <folder with their profiles>
import { join } from "node:path";
import { chromium, expect, type BrowserContext, type Page } from "@playwright/test";

const [step, shop, host, profiles] = process.argv.slice(2) as [string, string, string, string];
const PAGES = ["once", "again"] as const;
type Name = (typeof PAGES)[number];
/** The SDK looks once a second whether a survey fits. */
const LONG_ENOUGH = 4000;

/** One person with one browser, whose profile is on disk. Without an id it is a stranger. */
async function visit(name: string, id: string | null, go: (see: See) => Promise<void>) {
  const context: BrowserContext = await chromium.launchPersistentContext(join(profiles, name));
  const page = await context.newPage();
  page.on("pageerror", (error) => { throw error; });
  try {
    await go(new See(page, name, id));
  } finally {
    await context.close();
  }
}

class See {
  private page: Page;
  private name: string;
  private id: string | null;

  constructor(page: Page, name: string, id: string | null) {
    this.page = page;
    this.name = name;
    this.id = id;
  }

  async open(page: Name | "other") {
    const search = new URLSearchParams({ host, ...(this.id !== null && { id: this.id }) });
    await this.page.goto(`${shop}/page-${page}?${search}`);
    // Without surveys and flags from this server, nothing would show for the wrong reason.
    const surveys = await this.page.evaluate(
      () => new Promise<{ name: string }[]>((done) => (window as any).posthog.getSurveys(done, true)),
    );
    expect(surveys.map(({ name }) => name).sort(), this.name).toEqual(["Survey again", "Survey once"]);
    await this.page.waitForFunction("window.hasFlags === true");
  }

  question(page: Name) {
    return this.page.getByText(`What about ${page}?`);
  }

  async isAsked(page: Name) {
    await this.open(page);
    await expect(this.question(page), `${this.name} at ${page}`).toBeVisible({ timeout: 10_000 });
  }

  async isNotAsked(page: Name) {
    await this.open(page);
    await this.page.waitForTimeout(LONG_ENOUGH);
    await expect(this.question(page), `${this.name} at ${page}`).toHaveCount(0);
  }

  async answers(page: Name) {
    await this.isAsked(page);
    const sent = this.sent("survey sent");
    await this.page.getByRole("textbox").fill("It is fine");
    await this.page.getByRole("button", { name: "Submit" }).click();
    await sent;
  }

  async closes(page: Name) {
    await this.isAsked(page);
    const sent = this.sent("survey dismissed");
    await this.page.getByRole("button", { name: "Close survey" }).click();
    await sent;
  }

  /** The server has it, so nothing is lost when the browser closes. */
  private async sent(event: string) {
    const answer = await this.page.waitForResponse(
      (response) => response.request().method() === "POST" && (response.request().postData() ?? "").includes(`"${event}"`),
    );
    expect(answer.status()).toBe(200);
  }
}

async function before() {
  await visit("ann", "ann-moves", async (see) => {
    await see.answers("once");
    await see.answers("again");
    await see.isNotAsked("once");
  });
  await visit("bob", "bob-moves", async (see) => {
    await see.closes("once");
    await see.closes("again");
  });
  await visit("stranger", null, async (see) => {
    await see.answers("once");
    await see.closes("again");
  });
  // They were there, but saw no survey.
  await visit("kim", "kim-moves", (see) => see.open("other"));
  await visit("other stranger", null, (see) => see.open("other"));
}

async function after() {
  const nobody = async (see: See) => { for (const page of PAGES) await see.isNotAsked(page); };
  const everybody = async (see: See) => { for (const page of PAGES) await see.isAsked(page); };
  await Promise.all([
    visit("ann", "ann-moves", nobody),
    visit("bob", "bob-moves", nobody),
    visit("stranger", null, nobody),
  ]);
  await Promise.all([
    // Only the copied person knows it: another browser of the same people.
    visit("phone of ann", "ann-moves", nobody),
    visit("phone of bob", "bob-moves", nobody),
  ]);
  await Promise.all([
    visit("kim", "kim-moves", everybody),
    visit("other stranger", null, everybody),
    visit("new", null, everybody),
  ]);
}

await (step === "before" ? before() : after());
console.log(`surveys ${step} the move: as expected`);
