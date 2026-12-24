// The list of recordings by who the people are and what they did, filters copied from PostHog, and triggers.
import { expect, test } from "../fixtures.ts";

test("recordings are found by person, session and cohort, also with a filter of PostHog @slow", async ({ page, data, shot }) => {
  // Uploads wait up to 30 s for others, to share a file.
  test.setTimeout(120_000);
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const team = `/api/environments/${data.team.id}/`;
  const project = `/api/projects/${data.team.id}`;
  const internal = [{ key: "email", type: "person", operator: "not_icontains", value: "@us.example" }];
  const changed = await page.request.patch(team, { headers, data: { session_recording_opt_in: true, test_account_filters: internal } });
  expect(changed.status(), await changed.text()).toBe(200);

  const now = Date.now();
  // A session is found by the time in its id, as in PostHog.
  const time = (now - 600_000).toString(16).padStart(12, "0");
  const people = [
    { name: "ann", plan: "pro", email: "ann@example.com", browser: "Firefox", minutes: 5 },
    { name: "bob", plan: "free", email: "bob@example.com", browser: "Chrome", minutes: 1 },
    { name: "eve", plan: "pro", email: "eve@us.example", browser: "Chrome", minutes: 1 },
  ].map((one, index) => ({ ...one, session: `${time.slice(0, 8)}-${time.slice(8)}-7000-8000-00000000000${index}` }));
  await data.capture(
    people.flatMap(({ name, plan, email, browser, minutes, session }) =>
      [0, minutes].map((minute) => ({
        event: minute === 0 ? "$pageview" : "order completed",
        distinct_id: name,
        timestamp: new Date(now - 600_000 + minute * 60_000),
        properties: { $session_id: session, $browser: browser, $current_url: "https://shop.example.test/", $set: { plan, email } },
      })),
    ),
  );
  for (const { name, session } of people) {
    const start = now - 600_000;
    const items = [
      { type: 4, timestamp: start, data: { href: "https://shop.example.test/", width: 800, height: 600 } },
      { type: 2, timestamp: start, data: { node: { type: 0, id: 1, childNodes: [] }, initialOffset: { left: 0, top: 0 } } },
      { type: 3, timestamp: start + 5000, data: { source: 2, type: 2, id: 1, x: 1, y: 1 } },
      // Only ann moves the mouse a lot.
      ...(name === "ann" ? [1, 2, 3, 4].map((step) => ({ type: 3, timestamp: start + 5000 + step * 100, data: { source: 1, positions: [{ x: step, y: step, id: 1, timeOffset: 0 }] } })) : []),
    ];
    const properties = { token: data.team.token, distinct_id: name, $session_id: session, $window_id: session, $lib: "web", $snapshot_data: items };
    const upload = await page.request.post("/s/", { data: [{ event: "$snapshot", properties }] });
    expect(upload.status()).toBe(200);
  }
  await expect(async () => {
    for (const { name, session } of people) expect((await data.api.recording(data.team, session)).length).toBe(name === "ann" ? 7 : 3);
  }).toPass({ timeout: 60_000 });
  const plans = "SELECT uniq(distinct_id) FROM events WHERE person.properties.plan IS NOT NULL";
  await expect.poll(async () => Number((await data.api.query(data.team, plans))[0]?.[0]), { timeout: 30_000 }).toBe(3);

  const list = `/project/${data.team.id}/replay`;
  // Those that still go on have a list of their own above the others.
  const table = page.getByRole("region", { name: "Recordings: rows" });
  const shows = async (names: string[]) => {
    for (const { name } of people) await expect(table.getByRole("button", { name: new RegExp(`^${name}@`) })).toHaveCount(names.includes(name) ? 1 : 0, { timeout: 15_000 });
  };
  const open = async (filters: Record<string, unknown>) => {
    // Short visits are hidden if nobody says how long they have to be.
    await page.goto(`${list}?min=0&${new URLSearchParams(Object.entries(filters).map(([key, value]) => [key, typeof value === "string" ? value : JSON.stringify(value)]))}`);
  };

  await test.step("a property of the person, picked in the form", async () => {
    await open({});
    await shows(["ann", "bob", "eve"]);
    await page.getByRole("button", { name: /^Filters/ }).click();
    await page.getByRole("button", { name: "Add filter" }).click();
    await expect(page.locator("input:focus")).toBeVisible();
    await page.keyboard.type("plan");
    await page.getByRole("group", { name: "Person properties" }).getByRole("option", { name: "plan", exact: true }).click();
    await page.getByRole("combobox", { name: "Values" }).fill("pro");
    await page.getByRole("option", { name: "pro" }).first().click();
    // Each change counts at once.
    await shows(["ann", "eve"]);
    await shot("replay-filter-form");
    await page.getByRole("switch", { name: "Leave out internal and test users" }).click();
    await shows(["ann"]);
  });

  await test.step("how much the mouse was used", async () => {
    await open({});
    await page.getByRole("button", { name: /^Filters/ }).click();
    await page.getByRole("button", { name: "Add filter" }).click();
    await expect(page.locator("input:focus")).toBeVisible();
    await page.keyboard.type("mouse activity");
    await page.getByRole("option", { name: "Mouse activity" }).first().click();
    await expect(page.getByRole("group", { name: "Filters that are on" }).getByText("At least 1 mouse events")).toBeVisible();
    await shows(["ann", "bob", "eve"]);
    await open({ mouse: 5 });
    await shows(["ann"]);
    await open({ mouse: 6 });
    await shows([]);
    await open({ mouse: 5, match: "any", properties: [{ type: "person", key: "plan", operator: "exact", value: ["free"] }] });
    await shows(["ann", "bob"]);
  });

  await test.step("properties of events and sessions, and a cohort", async () => {
    await open({ properties: [{ type: "event", key: "$browser", operator: "exact", value: ["Chrome"] }] });
    await shows(["bob", "eve"]);
    await open({ properties: [{ type: "event", key: "$browser", operator: "is_not", value: ["Chrome"] }] });
    await shows(["ann"]);
    await open({ properties: [{ type: "session", key: "$session_duration", operator: "gt", value: 200 }] });
    await shows(["ann"]);
    const cohort = await page.request.post(`${project}/cohorts/`, {
      headers,
      data: { name: "Free", filters: { properties: { type: "OR", values: [{ type: "AND", values: [{ type: "person", key: "plan", operator: "exact", value: ["free"] }] }] } } },
    });
    expect(cohort.ok(), await cohort.text()).toBe(true);
    const { id } = (await cohort.json()) as { id: number };
    // It is counted a moment later.
    await expect(async () => {
      await open({ properties: [{ type: "cohort", key: "id", operator: "in", value: id }] });
      await expect(table.getByRole("button", { name: /^bob@/ })).toHaveCount(1, { timeout: 2000 });
    }).toPass({ timeout: 30_000 });
    await shows(["bob"]);
  });

  await test.step("a filter copied from PostHog", async () => {
    const action = await page.request.post(`${project}/actions/`, { headers, data: { name: "Ordered with Chrome", steps: [{ event: "order completed", properties: [{ type: "event", key: "$browser", operator: "exact", value: ["Chrome"] }] }] } });
    expect(action.ok(), await action.text()).toBe(true);
    const { id } = (await action.json()) as { id: number };
    const filters = {
      date_from: "-7d",
      date_to: null,
      duration: [{ type: "recording", key: "duration", operator: "gt", value: 1 }],
      filter_test_accounts: true,
      filter_group: {
        type: "AND",
        values: [{ type: "AND", values: [
          { type: "actions", id, name: "Ordered with Chrome" },
          { type: "events", id: "$pageview", name: "$pageview" },
          { type: "recording", key: "visited_page", operator: "icontains", value: "shop.example" },
          { type: "recording", key: "click_count", operator: "gt", value: 0 },
        ] }],
      },
      order: "start_time",
    };
    const made = await page.request.post(`${project}/session_recordings/playlists`, { headers, data: { name: "Chrome orders", filters } });
    expect(made.status(), await made.text()).toBe(201);
    await open({});
    await page.getByRole("button", { name: /^Filters/ }).click();
    await page.getByRole("tab", { name: "Saved filters" }).click();
    await page.getByRole("button", { name: "Chrome orders", exact: true }).click();
    await expect(page).toHaveURL(/savedFilterId=/);
    await shows(["bob"]);
    await expect(page.getByRole("group", { name: "Filters that are on" }).getByText("Ordered with Chrome")).toBeVisible();
    await shot("replay-saved-filter");
  });
});

test("triggers for recordings reach the SDK", async ({ page, data, shot }) => {
  await data.capture([{ event: "order completed", distinct_id: "ann" }]);
  await data.flags([{ key: "record-me", filters: { groups: [{ properties: [], rollout_percentage: 100 }] } }]);
  await page.goto(`/project/${data.team.id}/replay/settings`);
  await expect(page.getByRole("switch", { name: "Record user sessions" })).toBeChecked();
  // Each condition is closed until somebody wants to change it, and saved at once.
  const older = page.getByRole("group").filter({ has: page.getByText("Older recording conditions") });
  const number = async (part: string, label: string, value: string) => {
    await page.getByText(part, { exact: true }).first().click();
    await page.getByLabel(label).fill(value);
    await page.getByLabel(label).press("Enter");
  };
  const pattern = async (part: string, label: string, value: string) => {
    await page.getByText(part, { exact: true }).click();
    await page.getByRole("button", { name: `Add to: ${label}` }).click();
    await page.getByRole("textbox", { name: "Regular expression for the address" }).fill(value);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("button", { name: `Edit ${value}` })).toBeVisible();
  };
  await number("Share of sessions", "Share of sessions (percent)", "12.5");
  await number("Shortest session", "Shortest session (seconds)", "2");
  await pattern("Address fits", "Start on these pages", "/checkout");
  await pattern("Blocked addresses", "Pause on these pages", "/admin");
  await page.getByText("Event sent", { exact: true }).click();
  await page.getByRole("combobox", { name: "Add an event" }).click();
  await page.getByRole("option", { name: "order completed" }).first().click();
  await expect(page.getByRole("button", { name: "Remove order completed" })).toBeVisible();
  await page.getByText("Feature flag", { exact: true }).click();
  await page.getByRole("combobox", { name: "Only record when this flag is on" }).click();
  await page.getByRole("option", { name: "record-me" }).click();
  await page.getByRole("combobox", { name: "How many conditions must fit" }).click();
  await page.getByRole("option", { name: "any", exact: true }).click();
  await shot("replay-triggers");
  await expect(async () => {
    const answer = await page.request.post("/flags/?v=2&config=true", { data: { token: data.team.token, distinct_id: "ann" } });
    const config = await answer.json();
    expect(config.heatmaps).toBe(false);
    expect(config.sessionRecording).toMatchObject({
      sampleRate: "0.125",
      minimumDurationMilliseconds: 2000,
      urlTriggers: [{ url: "/checkout", matching: "regex" }],
      urlBlocklist: [{ url: "/admin", matching: "regex" }],
      eventTriggers: ["order completed"],
      linkedFlag: "record-me",
      triggerMatchType: "any",
    });
  }).toPass({ timeout: 20_000 });

  // As copied from PostHog: SDKs then look at nothing else, so the older conditions are folded away.
  const groups = [{ id: "g", name: "Paying", sampleRate: 0.5, conditions: { matchType: "any", urls: [{ url: "/pay", matching: "regex" }] } }];
  const headers = { authorization: `Bearer ${data.accounts.apiKey}` };
  const settings = { session_recording_trigger_groups: { version: 2, groups } };
  expect((await page.request.patch(`/api/environments/${data.team.id}/`, { headers, data: { settings } })).status()).toBe(200);
  await page.reload();
  const group = page.getByRole("article", { name: "Paying" });
  await expect(group).toContainText("50%");
  await expect(group).toContainText("/pay");
  await page.getByText("Older recording conditions").click();
  await older.getByText("Address fits", { exact: true }).click();
  await expect(page.getByRole("button", { name: "Edit /checkout" })).toBeVisible();
  await page.getByRole("button", { name: "Stop using groups" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete all groups" }).click();
  await expect(group).toHaveCount(0);
  await page.reload();
  await expect(page.getByRole("switch", { name: "Record user sessions" })).toBeVisible();
  await expect(group).toHaveCount(0);
});
