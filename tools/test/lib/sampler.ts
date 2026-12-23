// CPU, memory and disk per service, once a second.
import { appendFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SERVICES, type Part, type Running } from "./stack.ts";

interface Sample {
  at: number;
  service: Part;
  cpuPercent: number;
  memoryMb: number;
  anonymousMb: number;
  writtenMb: number;
}

export interface Summary {
  cpuAverage: number;
  cpuP95: number;
  memoryPeak: number;
  anonymousStart: number;
  anonymousEnd: number;
  anonymousPeak: number;
  writtenMb: number;
  diskStartMb: number;
  diskEndMb: number;
}

const quantile = (values: number[], share: number) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * share))] ?? 0;
};
const mean = (values: number[]) => values.reduce((sum, value) => sum + value, 0) / Math.max(1, values.length);

export class Sampler {
  private stack: Running;
  private file: string;
  private every: number;
  private parts: Part[];
  private samples: Sample[] = [];
  private totals: { memory: number; cpu: number }[] = [];
  private last = new Map<Part, { at: number; cpu: number }>();
  private disk = new Map<Part, number>();
  private timer: NodeJS.Timeout | undefined;
  private start = Date.now();
  private pressures = { cpu: [] as number[], memory: [] as number[], io: [] as number[] };

  constructor(stack: Running, directory: string, every = 1) {
    this.stack = stack;
    this.every = every;
    this.parts = stack.parts ?? SERVICES;
    this.file = join(directory, "usage.csv");
    writeFileSync(this.file, "seconds,service,cpu_percent,memory_mb,anonymous_mb,written_mb\n");
  }

  async begin() {
    for (const service of this.parts) this.disk.set(service, await this.stack.diskMb(service));
    this.start = Date.now();
    this.sample();
    this.timer = setInterval(() => this.sample(), this.every * 1000);
  }

  private sample() {
    const at = Date.now();
    let rows = "";
    const total = { memory: 0, cpu: 0 };
    for (const service of this.parts) {
      const usage = this.stack.usage(service);
      const before = this.last.get(service);
      this.last.set(service, { at, cpu: usage.cpuSeconds });
      // The first one, and after a restart, when the counter begins again.
      if (!before || usage.cpuSeconds < before.cpu || usage.memoryMb === 0) continue;
      const cpuPercent = ((usage.cpuSeconds - before.cpu) / (at - before.at)) * 1e5;
      const { memoryMb, anonymousMb, writtenMb } = usage;
      const sample = { at: (at - this.start) / 1000, service, cpuPercent, memoryMb, anonymousMb, writtenMb };
      this.samples.push(sample);
      total.memory += anonymousMb;
      total.cpu += cpuPercent;
      rows += [sample.at, service, cpuPercent, memoryMb, anonymousMb, writtenMb]
        .map((value) => (typeof value === "number" ? value.toFixed(1) : value))
        .join(",") + "\n";
    }
    if (rows) {
      this.totals.push(total);
      appendFileSync(this.file, rows);
    }
    for (const kind of ["cpu", "memory", "io"] as const) this.pressures[kind].push(this.stack.pressure(kind));
  }

  /** Seconds since `begin`. */
  now = () => (Date.now() - this.start) / 1000;

  /** `since`: the growth is measured from there on, for a run with restarts before. */
  async end(since = 0) {
    clearInterval(this.timer);
    this.sample();
    const services = {} as Record<Part, Summary>;
    for (const service of this.parts) {
      const own = this.samples.filter((sample) => sample.service === service);
      const anonymous = own.map((sample) => sample.anonymousMb);
      const edge = Math.max(1, Math.floor(own.length / 10));
      services[service] = {
        cpuAverage: mean(own.map((sample) => sample.cpuPercent)),
        cpuP95: quantile(own.map((sample) => sample.cpuPercent), 0.95),
        memoryPeak: Math.max(0, ...own.map((sample) => sample.memoryMb)),
        anonymousStart: mean(anonymous.slice(0, edge)),
        anonymousEnd: mean(anonymous.slice(-edge)),
        anonymousPeak: Math.max(0, ...anonymous),
        writtenMb: (own.at(-1)?.writtenMb ?? 0) - (own[0]?.writtenMb ?? 0),
        diskStartMb: this.disk.get(service) ?? 0,
        diskEndMb: await this.stack.diskMb(service),
      };
    }
    return {
      services,
      totalAnonymousPeak: Math.max(0, ...this.totals.map((total) => total.memory)),
      totalCpuAverage: mean(this.totals.map((total) => total.cpu)),
      totalCpuP95: quantile(this.totals.map((total) => total.cpu), 0.95),
      pressureP95: Object.fromEntries(
        Object.entries(this.pressures).map(([kind, values]) => [kind, quantile(values, 0.95)]),
      ),
      outOfMemoryKills: this.stack.outOfMemoryKills(),
      growth: growth(this.samples.filter((sample) => sample.service === "app" && sample.at >= since).map((s) => [s.at, s.anonymousMb])),
    };
  }
}

export interface Growth {
  /** MB between the 2nd and the last quarter of the run. */
  mb: number;
  mbPerHour: number;
  /** It also rose from each of the last three quarters to the next. */
  steady: boolean;
}

/** 12 MB is more than the noise of an allocator in runs of a minute. */
export const leaks = (found: Growth) => found.steady && found.mb > 12;

/** Compares the lowest memory of the quarters of a run. The first one is warm-up.
 * A working set goes up and down; a leak lifts the lowest value every time. */
export function growth(points: [number, number][]): Growth {
  const size = Math.floor(points.length / 4);
  if (size < 5) return { mb: 0, mbPerHour: 0, steady: false };
  const quarter = (index: number) => {
    const own = points.slice(index * size, (index + 1) * size);
    // Not the very lowest, which may be a sample during a restart.
    return { at: mean(own.map(([at]) => at)), low: quantile(own.map(([, mb]) => mb), 0.1) };
  };
  const [second, third, fourth] = [quarter(1), quarter(2), quarter(3)];
  const mb = fourth.low - second.low;
  // Under a rising load the first step is much smaller than the second one.
  const step = Math.max(0.5, mb * 0.1);
  return {
    mb,
    mbPerHour: (mb / Math.max(1, fourth.at - second.at)) * 3600,
    steady: third.low - second.low >= step && fourth.low - third.low >= step,
  };
}
