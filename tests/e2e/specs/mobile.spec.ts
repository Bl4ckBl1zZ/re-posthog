// What the SDKs for phones send is stored, found and played. No phone takes part, see tests/fixtures/mobile/README.md.
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures.ts";

interface Upload {
  path: string;
  user_agent: string;
  content_type: string;
  content_encoding: string;
  body: { properties: { $session_id: string; $snapshot_data: unknown } }[];
}

const START = 1_767_225_600_000;
const read = (name: string) => readFileSync(new URL(`../../fixtures/mobile/${name}.json`, import.meta.url), "utf8");
const RED = "200,30,30";
const GREEN = "30,160,30";
const BLUE = "30,30,200";

/** The recorded pictures from the lowest to the highest, as they are on the screen. */
const pictures = (page: Page) =>
  page.evaluate(() => {
    const recorded = document.querySelector<HTMLIFrameElement>('iframe[title="Recorded page"]')?.contentDocument;
    return [...(recorded?.querySelectorAll("img") ?? [])].map((image) => {
      if (!image.complete || image.naturalWidth === 0) return "not loaded";
      const canvas = Object.assign(document.createElement("canvas"), { width: 1, height: 1 });
      const pen = canvas.getContext("2d")!;
      pen.drawImage(image, 0, 0, 1, 1);
      const [red = 0, green = 0, blue = 0, alpha = 0] = pen.getImageData(0, 0, 1, 1).data;
      // Compression changes colours a little.
      const near = (value: number, wanted: number) => Math.abs(value - wanted) < 12;
      const known = [[200, 30, 30], [30, 160, 30], [30, 30, 200]].find(([r = 0, g = 0, b = 0]) => near(red, r) && near(green, g) && near(blue, b));
      const { x, y, width, height } = image.getBoundingClientRect();
      return `${alpha < 255 ? "dark" : (known?.join() ?? `${red},${green},${blue}`)} at ${[x, y, width, height].map(Math.round).join()}`;
    });
  });

/** Everything that the inspector can show, and no recording that follows by itself. */
const CHOICES = JSON.stringify({ isDev: true, autoplay: null, console: ["info", "warn", "error"], network: ["fetch", "doc", "js", "css", "img", "other"] });

test("recordings of phones are stored, found and played @slow", async ({ page, data, shot }) => {
  // Uploads wait up to 30 s for others, to share a file.
  test.setTimeout(150_000);
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const settings = { capture_console_log_opt_in: true, capture_performance_opt_in: true };
  const changed = await page.request.patch(`/api/environments/${data.team.id}/`, { headers, data: { session_recording_opt_in: true, settings } });
  expect(changed.status(), await changed.text()).toBe(200);

  // As if it happened a minute ago.
  const start = Math.floor(Date.now() / 1000) * 1000 - 60_000;
  const text = [read("android"), read("ios")].map((file) =>
    file.replaceAll("phc_mobilefixture", data.team.token).replaceAll(/\b17672256\d{5}\b/g, (time) => String(Number(time) - START + start)),
  );
  const uploads = text.flatMap((file) => JSON.parse(file) as Upload[]);
  expect(uploads.map((one) => one.user_agent.split("/")[0])).toEqual(["posthog-android", "posthog-flutter", "posthog-ios"]);
  for (const one of uploads) {
    const sent = await page.request.post(one.path, {
      headers: { "user-agent": one.user_agent, "content-type": one.content_type, "content-encoding": one.content_encoding },
      data: gzipSync(JSON.stringify(one.body)),
    });
    expect(sent.status(), await sent.text()).toBe(200);
  }
  const [android, flutter, ios] = uploads.map((one) => one.body[0]?.properties.$session_id ?? "") as [string, string, string];
  await expect(async () => {
    for (const one of uploads) {
      const items = one.body.flatMap((event) => event.properties.$snapshot_data);
      expect((await data.api.recording(data.team, one.body[0]?.properties.$session_id ?? "")).length).toBe(items.length);
    }
  }).toPass({ timeout: 60_000 });

  const replay = `/project/${data.team.id}/replay`;
  await page.addInitScript((choices) => localStorage.setItem("replay preferences", choices), CHOICES);
  /** A recording plays by itself. This stops it at a moment. */
  const at = async (session: string, milliseconds: number) => {
    await page.goto(`${replay}/${session}`);
    await expect(page.locator('iframe[title="Recorded page"]')).toBeVisible();
    await page.getByRole("button", { name: "Pause (space)" }).click();
    await page.getByRole("slider", { name: "Position" }).fill(String(milliseconds));
  };
  const inspector = page.getByRole("complementary", { name: "Dev mode" });
  const shows = (wanted: string[]) => expect.poll(() => pictures(page), { timeout: 15_000 }).toEqual(wanted);
  const recorded = page.frameLocator('iframe[title="Recorded page"]');
  const phone = "0,0,360,800";

  await test.step("android", async () => {
    await at(android, 500);
    await shows([`${RED} at ${phone}`]);
    await at(android, 3000);
    await shows([`${BLUE} at ${phone}`]);
    await expect(recorded.getByText("Keyboard")).toBeVisible();
    await expect(inspector.getByRole("button", { name: /Basket: The basket is broken/ })).toHaveCount(1);
    await expect(inspector.getByRole("button", { name: /503.*\/basket/ })).toHaveCount(1);
    // The window before is gone, not just covered.
    await at(android, 5000);
    await shows([`${GREEN} at ${phone}`]);
    await expect(recorded.getByText("Keyboard")).toHaveCount(0);
    await at(android, 7000);
    await shows([`${GREEN} at ${phone}`, `dark at ${phone}`, `${BLUE} at 40,300,280,200`]);
    await shot("replay-android");
  });

  await test.step("a touch is shown while it plays", async () => {
    await at(android, 0);
    const touched = page.waitForFunction(() => document.querySelector(".replayer-mouse.touch-active") !== null, undefined, { polling: "raf", timeout: 15_000 });
    await page.getByRole("button", { name: "Play (space)" }).click();
    await touched;
    // All the changes one after the other, not by a jump.
    await shows([`${GREEN} at ${phone}`, `dark at ${phone}`, `${BLUE} at 40,300,280,200`]);
  });

  await test.step("flutter", async () => {
    await at(flutter, 1000);
    await shows([`${RED} at ${phone}`]);
    await at(flutter, 3000);
    await shows([`${GREEN} at ${phone}`]);
  });

  await test.step("ios", async () => {
    await at(ios, 500);
    await shows([`${RED} at 0,0,390,844`]);
    await expect(inspector.getByRole("button", { name: /The basket is broken/ })).toHaveCount(1);
    await at(ios, 5000);
    await shows([`${GREEN} at 0,0,390,844`, `${BLUE} at 40,300,310,200`]);
    await shot("replay-ios");
  });

  await test.step("found by what the console says", async () => {
    // Short visits are hidden if nobody says how long they have to be.
    await page.goto(`${replay}?console=basket+is+broken&min=0`);
    const rows = page.getByRole("region", { name: "Recordings: rows" }).getByRole("listitem");
    await expect(rows).toHaveCount(2);
    const opened = new Set<string | null>();
    for (const row of await rows.all()) {
      await row.getByRole("button").first().click();
      await expect(row).toHaveAttribute("aria-current", "true");
      await expect(page).toHaveURL(/sessionRecordingId=/);
      opened.add(new URL(page.url()).searchParams.get("sessionRecordingId"));
    }
    expect(opened).toEqual(new Set([android, ios]));
  });
});
