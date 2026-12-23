// How long each test took on a VM with 4 CPUs. Only decides the order and the parts, so it may be
// old: a new test counts as DEFAULT. Every run prints the slowest ones and writes `times.json`.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { FullResult, Reporter, TestCase, TestResult, TestStep } from "@playwright/test/reporter";

export const times = JSON.parse(readFileSync(join(import.meta.dirname, "times.json"), "utf8")) as Record<string, number>;
const DEFAULT = 8;
export const secondsOf = (title: string) => times[title] ?? DEFAULT;
/** They start first, so that no long one is left alone at the end. */
export const LONG = 15;

const round = (ms: number) => Math.round(ms / 100) / 10;

export default class Times implements Reporter {
  private tests: { title: string; ms: number }[] = [];
  private before = 0;
  private waits = 0;
  private begin = Date.now();

  onTestEnd(test: TestCase, result: TestResult) {
    this.tests.push({ title: test.title, ms: result.duration });
    const look = (step: TestStep) => {
      if (/^Wait for timeout/i.test(step.title)) this.waits += step.duration;
      else step.steps.forEach(look);
    };
    for (const step of result.steps) {
      if (step.title === "Before Hooks") this.before += step.duration;
      look(step);
    }
  }

  onEnd(_: FullResult) {
    // `--list` runs none.
    if (!this.tests.length) return;
    const tests = this.tests.sort((a, b) => b.ms - a.ms);
    const sum = tests.reduce((all, { ms }) => all + ms, 0);
    console.log(`time: ${tests.length} browser tests ${round(Date.now() - this.begin)} s, one after the other ${round(sum)} s, of that ${round(this.before)} s before the tests and ${round(this.waits)} s of fixed waits`);
    for (const { title, ms } of tests.slice(0, 20)) console.log(`time:   ${round(ms).toFixed(1).padStart(5)} s  ${title}`);
    if (process.env.E2E_RESULTS) writeFileSync(join(process.env.E2E_RESULTS, "times.json"), JSON.stringify(Object.fromEntries(tests.map(({ title, ms }) => [title, round(ms)])), null, 1));
  }
}
