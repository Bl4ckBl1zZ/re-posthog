// The whole product in three containers: Postgres, ClickHouse and one app binary,
// each on a small disk of its own, so that tests can cut the power, fill the disks,
// slow down the databases, move the clock and limit CPU and memory of all three together.
import { execFile, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { cpus } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";


const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set. Run this with: dev run <lane> . -- bash tools/test/run ...`);
  return value;
};

export const LANE = env("LANE");
export const LANE_DIR = env("LANE_DIR");
const PORT = Number(env("LANE_PORT_FIRST"));
/** Ports for proxies and pages of the tests, next to the one of the app. */
export const port = (offset: number) => PORT + offset;

export type Service = "postgres" | "clickhouse" | "app";
export const SERVICES: Service[] = ["postgres", "clickhouse", "app"];
/** With the proxy in front of the app, which most suites leave out. */
export type Part = Service | "gate";

export function run(command: string, args: string[], input?: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const child = execFile(command, args, { maxBuffer: 64 << 20 }, (error, stdout, stderr) => {
      if (error) reject(new Error(`${command} ${args.slice(0, 6).join(" ")}: ${stderr.trim() || error.message}`));
      else resolve(stdout);
    });
    // A program that ends before it reads its input: the exit code says how it went.
    child.stdin?.on("error", () => {});
    child.stdin?.end(input);
  });
}

interface Container {
  image: string;
  command: string[] | null;
  environment: Record<string, string | null>;
  mem_limit: string;
  pids_limit?: number;
  shm_size?: string;
  read_only?: boolean;
  user?: string;
  cap_drop?: string[];
  cap_add?: string[];
  security_opt?: string[];
  tmpfs?: string[];
  ulimits?: Record<string, { soft: number; hard: number }>;
  networks: Record<string, { aliases?: string[] } | null>;
  volumes?: { source: string; target: string }[];
  configs?: { source: string; target: string }[];
  healthcheck: { test: string[]; interval: string; timeout: string; retries: number; start_period: string; start_interval: string };
}
interface Shipped {
  services: Record<Part, Container>;
  networks: Record<string, { internal?: boolean }>;
  configs: Record<string, { content: string }>;
}

/** What people install. All suites run with it, so that a limit or a right that the
 * product does not get on a server is missing here too. */
async function shipped(publicUrl: string, gate = false): Promise<Shipped> {
  const settings = {
    ANALYTICS_IMAGE: "built", PUBLIC_URL: publicUrl, SECRET_KEY: Buffer.alloc(32, 7).toString("base64"),
    POSTGRES_PASSWORD: "dev", CLICKHOUSE_PASSWORD: "dev", CLICKHOUSE_READ_PASSWORD: "dev", GATE_UPSTREAM: addresses.app,
  };
  const file = new URL(`../../../deploy/compose${gate ? ".gate" : ""}.yml`, import.meta.url).pathname;
  const args = ["compose", "--env-file", "/dev/null", "-f", file, "config", "--format", "json"];
  return JSON.parse(await run("env", [...Object.entries(settings).map((pair) => pair.join("=")), "docker", ...args]));
}

const quiet = (command: string, args: string[]) => run(command, args).catch(() => "");

export async function until<T>(what: string, seconds: number, test: () => Promise<T>): Promise<NonNullable<T>> {
  let [left, before] = [seconds * 1000, Date.now()];
  let last: unknown;
  for (;;) {
    try {
      const value = await test();
      if (value) return value;
    } catch (error) {
      last = error;
    }
    // A computer that slept in between has not waited that long.
    const at = Date.now();
    left -= Math.min(30_000, Math.max(0, at - before));
    before = at;
    if (left < 0) {
      const cause = last instanceof Error ? `: ${last.message}` : "";
      throw new Error(`${what} did not happen within ${seconds} s${cause}`);
    }
    await sleep(100);
  }
}

export interface Options {
  binary: string;
  /** Extra settings of the app, such as FAULTS. */
  env?: Record<string, string>;
  /** Directory served under /static/ by the stand-in. */
  assets?: string;
  /** Of each service. Files take only what is written. */
  diskGb?: number;
  /** Lets `setClock` work, with libfaketime. */
  clock?: boolean;
  /** Limit for all together. */
  limits?: { cpus: number; memoryMb: number };
  /** With the gate, and everything goes through it. */
  gate?: boolean;
}

export interface Usage {
  cpuSeconds: number;
  memoryMb: number;
  /** Without page cache, which the kernel takes back when needed. */
  anonymousMb: number;
  writtenMb: number;
}

/** What the sampler and the generator need of a stack. */
export interface Running {
  /** Without a proxy in between, for load. */
  readonly directUrl: string;
  /** What is measured, if it is more than SERVICES. */
  readonly parts?: Part[];
  /** Zeroes while the service is down. */
  usage(service: Part): Usage;
  pressure(kind: "cpu" | "memory" | "io"): number;
  outOfMemoryKills(): number;
  diskMb(service: Part): Promise<number>;
}

const dir = join(LANE_DIR, "stack");
/** Below it, one mounted disk for each service. */
const mount = join(dir, "disk");
const diskOf = (service: Service) => join(mount, service);
const imageOf = (service: Service) => join(dir, `${service}.img`);
const name = (service: Part) => `${LANE}-test-${service}`;
/** The networks of deploy/compose.yml, each with half of the addresses. */
const networkOf = { web: `${LANE}-test`, data: `${LANE}-test-data` };
const slice = `rwtest_${LANE}.slice`;
const address = (last: number) => `10.211.${Math.floor(PORT / 100) % 256}.${last}`;
const addresses = { postgres: address(2), clickhouse: address(3), app: address(132), gate: address(133) };
const inNetwork = { web: { app: addresses.app, gate: addresses.gate }, data: { postgres: addresses.postgres, clickhouse: addresses.clickhouse, app: address(4) } };

/** Positions are where the store is, and the end of the batch that it has begun. */
export interface StoreCut {
  batch: [number, number | null];
  at_cut: [number, number | null];
  durable: [number, number | null];
  /** Seconds after the beginning of the store. */
  after: number;
  /** If it had ended by then. */
  stored_after: number | null;
  /** Of recordings, made since the beginning of the store. */
  files: string[];
}

export class Stack implements Running {
  /** Without a proxy in between, for load, or through the gate if there is one. */
  readonly directUrl: string;
  readonly parts: Part[];
  /** On localhost, which browsers treat as secure. */
  readonly url = `http://127.0.0.1:${port(0)}`;
  private options: Options;
  private killsBefore = 0;
  private clock: string[] = [];
  private paths: Partial<Record<Part, string>> = {};

  private constructor(options: Options) {
    this.options = options;
    this.parts = options.gate ? [...SERVICES, "gate"] : SERVICES;
    this.directUrl = `http://${options.gate ? addresses.gate : addresses.app}:8000`;
  }

  static async start(options: Options): Promise<Stack> {
    await Stack.clean();
    const stack = new Stack(options);
    const begin = Date.now();
    try {
      await stack.create();
      console.log(`time: starting the stack ${((Date.now() - begin) / 1000).toFixed(1)} s`);
    } catch (error) {
      console.error(await stack.logs("app", 20));
      await Stack.clean();
      throw error;
    }
    return stack;
  }

  /** Removes what this or an interrupted run left behind. */
  static async clean(): Promise<void> {
    await quiet("docker", ["rm", "-f", "-v", ...SERVICES.map(name), name("gate"), `${LANE}-test-neighbour`]);
    // On a VM the lanes share this folder. The containers of another one that was cut off
    // have other names, and still hold the disks here.
    const ids = (await quiet("docker", ["ps", "-aq", "--filter", "label=job=rewrite"])).split("\n").filter(Boolean);
    for (const id of ids) {
      const sources = await quiet("docker", ["inspect", "-f", "{{range .Mounts}}{{println .Source}}{{end}}", id]);
      if (sources.split("\n").some((source) => source.startsWith(`${dir}/`))) await quiet("docker", ["rm", "-f", "-v", id]);
    }
    await quiet("docker", ["network", "rm", ...Object.values(networkOf)]);
    if (!existsSync(dir)) return;
    await unmount();
    await run("sudo", ["rm", "-rf", "--one-file-system", dir]);
  }

  private async create() {
    const { diskGb = 8, limits } = this.options;
    for (const service of SERVICES) {
      mkdirSync(diskOf(service), { recursive: true });
      await run("truncate", ["-s", `${diskGb}G`, imageOf(service)]);
      await run("mkfs.ext4", ["-q", "-m", "0", imageOf(service)]);
    }
    await mountAll();
    // The programs must not meet `lost+found`, and Postgres wants an empty directory.
    for (const service of SERVICES) await run("sudo", ["mkdir", "-m", "777", join(diskOf(service), "data")]);
    await this.limit(limits);
    this.killsBefore = this.countKills();
    const product = await shipped(this.url, this.options.gate);
    for (const [key, half] of [["data", 0], ["web", 128]] as const) {
      const internal = product.networks[key]?.internal ? ["--internal"] : [];
      await run("docker", [
        "network", "create", "--label", "job=rewrite", "--label", `lane=${LANE}`, ...internal,
        "--subnet", `${address(half)}/25`, networkOf[key],
      ]);
    }
    for (const [key, { content }] of Object.entries(product.configs)) writeFileSync(join(dir, `${key}.xml`), content);
    await Promise.all([this.container("postgres", product), this.container("clickhouse", product)]);
    await Promise.all([this.ready("postgres", 60), this.ready("clickhouse", 60)]);
    const settings: Record<string, string> = { ...this.options.env };
    if (this.options.clock) {
      const library = (await run("sh", ["-c", "ls /usr/lib/*/faketime/libfaketime.so.1"])).trim();
      writeFileSync(join(dir, "clock"), "+0\n");
      Object.assign(settings, {
        LD_PRELOAD: "/faketime.so", FAKETIME_TIMESTAMP_FILE: "/clock/clock", FAKETIME_NO_CACHE: "1",
        // As with a real clock that is set: timers go on.
        FAKETIME_DONT_FAKE_MONOTONIC: "1",
      });
      this.clock = ["-v", `${library}:/faketime.so:ro`, "-v", `${dir}:/clock:ro`];
    }
    const assets = this.options.assets ? ["-v", `${realpathSync(this.options.assets)}:/assets:ro`, "-e", "ASSETS_DIR=/assets"] : [];
    await this.container("app", product, settings, [
      ...assets,
      ...this.clock,
      "-p", `127.0.0.1:${port(0)}:8000`,
      "-v", `${realpathSync(this.options.binary)}:/analytics:ro`,
      // The user of the Dockerfile. Its image is empty, but this binary needs glibc,
      // which any recent image has.
      "--user", "65532:65532", "--entrypoint", "/analytics",
    ], [product.services.postgres.image, "serve"]);
    if (this.options.gate) await this.container("gate", product);
    await this.ready("app", 90);
    // For seed.ts. Far above the ids that the product gives, so they never meet.
    await this.sql("CREATE SEQUENCE test_ids START 1000000;");
  }

  /** Also for a stack that runs, for example after its data was made. */
  async limit(limits: Options["limits"]) {
    const memory = limits ? `${limits.memoryMb}M` : "infinity";
    await run("sudo", [
      "systemctl", "set-property", "--runtime", slice,
      `CPUQuota=${limits ? `${limits.cpus * 100}%` : ""}`, `MemoryMax=${memory}`,
      `MemorySwapMax=${limits ? "0" : "infinity"}`,
      // Programs choose their number of threads by the CPUs they see, and a quota
      // does not show. These are two threads of one core, like 2 vCPU of a server, also
      // with a quota below that, which stands for slower ones.
      `AllowedCPUs=${limits ? `${cpus().length - Math.max(2, Math.ceil(limits.cpus))}-${cpus().length - 1}` : ""}`,
    ]);
  }

  /** As Compose would start it, but on a disk of its own, and without `restart`: a
   * program that ends by itself must not go unnoticed. */
  private async container(service: Part, product: Shipped, env: Record<string, string> = {}, more: string[] = [], program?: string[]) {
    const shipped = product.services[service];
    const { healthcheck: health, volumes = [], networks } = shipped;
    const [kind, ...test] = health.test;
    if (kind !== "CMD" && kind !== "CMD-SHELL") throw new Error(`unknown health check ${kind}`);
    const binds: string[] = [];
    for (const [index, { target }] of volumes.entries()) {
      // The first has the data. Another is the place for backups.
      const path = join(mount, service, index === 0 ? "data" : `more${index}`);
      if (index > 0) await run("sudo", ["mkdir", "-m", "777", path]);
      binds.push(`${path}:${target}`);
    }
    for (const { source, target } of shipped.configs ?? []) binds.push(`${join(dir, `${source}.xml`)}:${target}:ro`);
    const each = (flag: string, values: string[] = []) => values.flatMap((value) => [flag, value]);
    const id = await run("docker", [
      "run", "-d", "--name", name(service), "--label", "job=rewrite", "--label", `lane=${LANE}`,
      "--cgroup-parent", slice, "--memory", shipped.mem_limit,
      ...(shipped.pids_limit ? ["--pids-limit", String(shipped.pids_limit)] : []),
      ...(shipped.shm_size ? ["--shm-size", shipped.shm_size] : []),
      ...(shipped.read_only ? ["--read-only"] : []),
      ...(shipped.user ? ["--user", shipped.user] : []),
      ...each("--cap-drop", shipped.cap_drop),
      ...each("--cap-add", shipped.cap_add),
      ...each("--security-opt", shipped.security_opt),
      ...each("--tmpfs", shipped.tmpfs),
      ...each("--ulimit", Object.entries(shipped.ulimits ?? {}).map(([key, { soft, hard }]) => `${key}=${soft}:${hard}`)),
      ...each("--network", Object.entries(networks).map(([key, options]) => {
        const network = key as keyof typeof networkOf;
        const ip = (inNetwork[network] as Partial<Record<Part, string>>)[service];
        return [`name=${networkOf[network]}`, `ip=${ip}`, ...(options?.aliases ?? []).map((alias) => `alias=${alias}`)].join(",");
      })),
      ...each("-e", Object.entries({ ...shipped.environment, ...env }).map(([key, value]) => `${key}=${value ?? ""}`)),
      ...each("-v", binds),
      "--health-cmd", test.join(" "), "--health-interval", health.interval, "--health-timeout", health.timeout,
      "--health-retries", String(health.retries), "--health-start-period", health.start_period,
      "--health-start-interval", health.start_interval,
      ...more, ...(program ?? [shipped.image, ...(shipped.command ?? [])]),
    ]);
    this.paths[service] = `/sys/fs/cgroup/${slice}/docker-${id.trim()}.scope`;
  }

  /** A script of a test as a server on port 8000, next to the app. Returns its address, which
   * is the same for the app and for the test. */
  async neighbour(script: string): Promise<string> {
    const image = readFileSync(join(import.meta.dirname, "../../../Dockerfile"), "utf8").match(/ (node:\S+) AS web$/m)?.[1];
    if (!image) throw new Error("the Dockerfile has no image with Node");
    await run("docker", [
      "run", "-d", "--name", `${LANE}-test-neighbour`, "--label", "job=rewrite", "--label", `lane=${LANE}`,
      "--memory", "128m", "--read-only", "--user", "65532:65532", "--cap-drop", "ALL",
      "--network", `name=${networkOf.web},ip=${address(134)}`, "-v", `${realpathSync(script)}:/server.mjs:ro`,
      image, "node", "/server.mjs",
    ]);
    const url = `http://${address(134)}:8000`;
    await until("the server next to the app is ready", 30, async () => (await fetch(url, { signal: AbortSignal.timeout(2000) })).ok);
    return url;
  }

  async healthy(service: Service): Promise<boolean> {
    if (service === "postgres") {
      const answer = await quiet("docker", ["exec", name(service), "pg_isready", "-h", addresses.postgres, "-U", "analytics", "-d", "analytics"]);
      return answer.includes("accepting");
    }
    const url = service === "app" ? `${this.directUrl}/_ready` : `http://${addresses.clickhouse}:8123/ping`;
    const response = await fetch(url, { signal: AbortSignal.timeout(2000) });
    return response.ok;
  }

  ready(service: Service, seconds: number) {
    return until(`${service} is ready`, seconds, () => this.healthy(service));
  }

  kill = (service: Part) => run("docker", ["kill", "-s", "KILL", name(service)]);
  /** As Compose does for an update, with the time that deploy/compose.yml gives the app. */
  stopApp = () => run("docker", ["stop", "-t", "40", name("app")]);
  startService = (service: Part) => run("docker", ["start", name(service)]);
  pause = (service: Service) => run("docker", ["pause", name(service)]);
  resume = (service: Service) => run("docker", ["unpause", name(service)]);

  async running(service: Part): Promise<boolean> {
    return (await run("docker", ["inspect", "-f", "{{.State.Running}}", name(service)])).trim() === "true";
  }

  /** Makes the set-up durable. The Postgres image writes pg_hba.conf without fsync, so
   * a power cut seconds after its first start would leave it unusable. */
  settle = () => Promise.all(SERVICES.map((service) => run("sync", ["-f", diskOf(service)])));

  /** Everything that was not fsynced is gone, as when the power fails. First no program
   * runs any more, but what the kernel is doing at that moment goes on, so a write or a
   * sync can be cut in the middle. Then the file systems stop at once without writing
   * their caches, and the processes are killed. */
  cutPower = () => this.stopDisks(true);

  /** The same without stopping the programs first: disks that die under a running server.
   * ext4 can then say that a sync has worked although its data is gone. */
  loseDisks = () => this.stopDisks(false);

  /** One of the two, `delay` seconds after the app begins to store a batch of recordings.
   * Says what was going on then, and what of it is on the disk. */
  async cutStore(frozen: boolean, delay: number): Promise<StoreCut> {
    const script = join(import.meta.dirname, "../../../tests/crash/cut_store.py");
    const data = join(diskOf("app"), "data");
    const positions = join(data, "log/replay/positions");
    const groups = SERVICES.map((service) => this.paths[service] ?? "/none");
    const cut = await run("sudo", ["python3", script, "cut", positions, join(data, "blobs/replay"), String(delay), frozen ? "1" : "0", ...groups, ...SERVICES.map(diskOf)]);
    await this.renewDisks();
    return { ...JSON.parse(cut), ...JSON.parse(await run("sudo", ["python3", script, "read", positions])) };
  }

  private async stopDisks(frozen: boolean) {
    const stop = `import fcntl,os,struct,sys,time
half=len(sys.argv)//2+1
disks=[os.open(path,os.O_RDONLY) for path in sys.argv[half:]]
for path in sys.argv[1:half]:
  try:
    with open(path+"/cgroup.freeze","w") as file: file.write("1")
  except FileNotFoundError: pass
time.sleep(0.001)
for disk in disks: fcntl.ioctl(disk,0x8004587D,struct.pack("I",2))`;
    // Not quite at the same time.
    const one = "import fcntl,os,struct,sys;fcntl.ioctl(os.open(sys.argv[1],os.O_RDONLY),0x8004587D,struct.pack('I',2))";
    const groups = SERVICES.map((service) => this.paths[service] ?? "/none");
    if (frozen) await run("sudo", ["python3", "-c", stop, ...groups, ...SERVICES.map(diskOf)]);
    else await Promise.all(SERVICES.map((service) => run("sudo", ["python3", "-c", one, diskOf(service)])));
    await this.renewDisks();
  }

  private async renewDisks() {
    await Promise.all(SERVICES.map((service) => this.kill(service).catch(() => "")));
    await unmount();
    await mountAll();
  }

  async fillDisk(service: Service) {
    const mount = diskOf(service);
    const free = async () => Number((await run("df", ["--output=avail", "-B1", mount])).split("\n")[1]);
    // Several times, because what is running frees some space again.
    for (let part = 0; part < 20; part++) {
      const left = await free();
      if (left < 1 << 20) return;
      await quiet("sudo", ["fallocate", "-l", String(left), join(mount, `filler${part}`)]);
      await quiet("sudo", ["dd", "if=/dev/zero", `of=${join(mount, `rest${part}`)}`, "bs=4k"]);
    }
    throw new Error(`the disk still has ${await free()} bytes, so it is not full`);
  }

  async freeDisks() {
    await run("sudo", ["sh", "-c", `rm -f "${mount}"/*/filler* "${mount}"/*/rest*`]);
    // Without this, a power cut in the next seconds brings the files back.
    await this.settle();
  }

  /** The service runs for a tenth of the time, so everything takes about ten times as
   * long and stalls, until the work is done. */
  async slowDown(services: Service[], work: () => Promise<unknown>) {
    let ends = false;
    const slow = async (service: Service) => {
      while (!ends) {
        await this.pause(service);
        await sleep(1800);
        await this.resume(service);
        await sleep(200);
      }
    };
    const slowing = services.map(slow);
    try {
      await work();
    } finally {
      ends = true;
      await Promise.all(slowing);
    }
  }

  /** Moves the clock of the app away from the real one. */
  setClock(seconds: number) {
    // In place: the container has this very file.
    writeFileSync(join(dir, "clock"), `${seconds < 0 ? "" : "+"}${seconds}\n`);
  }

  /** New, empty databases. The app must not be running. */
  async emptyDatabases() {
    const sql = "DROP DATABASE analytics WITH (FORCE);\nCREATE DATABASE analytics;";
    await run("docker", ["exec", "-i", name("postgres"), "psql", "-q", "-v", "ON_ERROR_STOP=1", "-U", "analytics", "-d", "postgres"], sql);
    await this.clickhouse("DROP DATABASE analytics SYNC; CREATE DATABASE analytics;");
    // Its files belong to the databases that are gone.
    await run("sudo", ["find", join(diskOf("app"), "data"), "-mindepth", "1", "-delete"]);
  }

  clickhouse = (text: string) =>
    run("docker", ["exec", "-i", name("clickhouse"), "clickhouse-client", "--user", "analytics", "--password", "dev", "-d", "default", "--multiquery"], text);

  /** Both schemas as text, to compare them. */
  async schema(): Promise<string> {
    const postgres = await run("docker", ["exec", name("postgres"), "pg_dump", "-s", "-T", "public.test_ids", "-U", "analytics", "analytics"]);
    const applied = await this.sql("SELECT version, success FROM _sqlx_migrations ORDER BY version;");
    const clickhouse = await this.clickhouse(
      "SELECT create_table_query FROM system.tables WHERE database = 'analytics' ORDER BY name FORMAT TSVRaw; " +
      "SELECT DISTINCT name FROM analytics.schema_migrations ORDER BY name FORMAT TSVRaw;",
    );
    // pg_dump writes a random word into each dump.
    const lines = postgres.split("\n").filter((line) => !/^\\(un)?restrict /.test(line));
    return [...lines, applied, clickhouse].join("\n");
  }

  sql = sql;

  /** In the database of the product. `{postgres}` becomes the address of Postgres. */
  analytics = (text: string) =>
    run("docker", ["exec", "-i", name("clickhouse"), "clickhouse-client", "--user", "analytics", "--password", "dev", "-d", "analytics"],
      text.replaceAll("{postgres}", `${addresses.postgres}:5432`));

  async logs(service: Part, lines = 200): Promise<string> {
    return new Promise((resolve) => {
      const child = spawn("docker", ["logs", "--tail", String(lines), name(service)]);
      let text = "";
      child.stdout.on("data", (data) => (text += data));
      child.stderr.on("data", (data) => (text += data));
      child.on("close", () => resolve(text));
      child.on("error", () => resolve(""));
    });
  }

  /** For a person who wants to know why a service does not start. */
  async state(): Promise<string> {
    const parts = await Promise.all(this.parts.map(async (part) => {
      const format = "{{.State.Status}}, exit code {{.State.ExitCode}}, killed for memory: {{.State.OOMKilled}}, restarts {{.RestartCount}}, started {{.State.StartedAt}}, health {{.State.Health.Status}}";
      const lines = (await this.logs(part, 40)).split("\n").map((line) => line.slice(0, 400));
      return `\n${part}: ${await quiet("docker", ["inspect", "-f", format, name(part)])}${this.memory(part)}\n${lines.join("\n")}`;
    }));
    const disks = await quiet("df", ["-m", ...SERVICES.map(diskOf)]);
    const kernel = await quiet("sudo", ["sh", "-c", "dmesg | grep -i 'ext4\\|loop\\|I/O\\|oom\\|memcg\\|killed process' | tail -n 60"]);
    return [...parts, disks, kernel].join("\n");
  }

  /** What the kernel counts for the service, which can be more than its processes use. */
  private memory(service: Part): string {
    try {
      const read = (file: string) => readFileSync(join(this.paths[service] ?? "", file), "utf8");
      const lines = `${read("memory.stat")}${read("memory.events")}`.split("\n");
      const wanted = /^(anon|file|kernel|shmem|file_dirty|file_writeback|max|oom|oom_kill) /;
      return `memory: current ${read("memory.current").trim()}, peak ${read("memory.peak").trim()}, ${lines.filter((line) => wanted.test(line)).join(", ")}`;
    } catch {
      return "memory: no cgroup, so it does not run";
    }
  }

  /** Zeroes while the service is down. */
  usage(service: Part): Usage {
    const path = this.paths[service] ?? "";
    const read = (file: string) => {
      try {
        return readFileSync(join(path, file), "utf8");
      } catch {
        return "";
      }
    };
    const field = (text: string, key: string) => Number(text.match(new RegExp(`^${key} (\\d+)`, "m"))?.[1] ?? 0);
    const written = [...read("io.stat").matchAll(/wbytes=(\d+)/g)].map((match) => Number(match[1]));
    return {
      cpuSeconds: field(read("cpu.stat"), "usage_usec") / 1e6,
      memoryMb: Number(read("memory.current")) / 2 ** 20,
      anonymousMb: field(read("memory.stat"), "anon") / 2 ** 20,
      // One write is counted for the loop device and for the disk below it.
      writtenMb: Math.max(0, ...written) / 2 ** 20,
    };
  }

  /** How long tasks of the stack waited, in % of the last 10 seconds. */
  pressure(kind: "cpu" | "memory" | "io"): number {
    try {
      const text = readFileSync(`/sys/fs/cgroup/${slice}/${kind}.pressure`, "utf8");
      return Number(text.match(/some avg10=([\d.]+)/)?.[1] ?? 0);
    } catch {
      return 0;
    }
  }

  /** Since the start of this stack. The counter itself outlives it. */
  outOfMemoryKills = () => this.countKills() - this.killsBefore;

  private countKills(): number {
    try {
      const text = readFileSync(`/sys/fs/cgroup/${slice}/memory.events`, "utf8");
      return Number(text.match(/^oom_kill (\d+)/m)?.[1] ?? 0);
    } catch {
      return 0;
    }
  }

  async diskMb(service: Part): Promise<number> {
    if (service === "gate") return 0;
    const text = await quiet("sudo", ["du", "-sm", join(mount, service)]);
    return Number(text.split("\t")[0] || 0);
  }
}

/** Also works in another process than the one that started the stack. */
export const sql = (text: string) =>
  run("docker", ["exec", "-i", name("postgres"), "psql", "-qAt", "-v", "ON_ERROR_STOP=1", "-U", "analytics", "-d", "analytics"], text);

async function unmount() {
  // `mount` itself was the one disk of an older version of this file.
  for (const path of [...SERVICES.map(diskOf), mount]) {
    for (let attempt = 0; await quiet("findmnt", ["-n", path]); attempt++) {
      if (attempt === 100) throw new Error(`${path} is still in use`);
      await quiet("sudo", ["umount", path]);
      await sleep(100);
    }
  }
  // Services with mounts of their own, such as wsl-pro-service, got a copy of ours when they
  // started, and that keeps a disk alive. Mounted again now, it would be the one that lost
  // its power. So it is unmounted in those copies too.
  const release = 'for file in $(grep -ls " $1 " /proc/[0-9]*/mountinfo); do pid=${file#/proc/}; nsenter -t "${pid%/*}" -m umount "$1" 2>/dev/null; done; true';
  for (const service of SERVICES) {
    for (let attempt = 0; (await run("sudo", ["losetup", "-j", imageOf(service)])).trim(); attempt++) {
      if (attempt === 100) throw new Error(`the disk of ${service} is still in use`);
      await run("sudo", ["sh", "-c", release, "sh", diskOf(service)]);
      await sleep(100);
    }
  }
}

async function mountAll() {
  for (const service of SERVICES) {
    // Past the page cache. Its memory for the image would count for the container that
    // writes, which cannot free it there, and Postgres was killed for it.
    const device = (await run("sudo", ["losetup", "--direct-io=on", "-f", "--show", imageOf(service)])).trim();
    try {
      await run("sudo", ["mount", device, diskOf(service)]);
      const direct = readFileSync(`/sys/block/${device.replace("/dev/", "")}/loop/dio`, "utf8").trim();
      if (direct !== "1") throw new Error(`the disk of ${service} does not write past the page cache`);
    } finally {
      // It is mounted, so the kernel waits with this until it is not.
      await run("sudo", ["losetup", "-d", device]);
    }
  }
}

/** A place for results that the next sync does not delete. */
export function results(suite: string): string {
  const path = join(LANE_DIR, "results", suite, new Date().toISOString().replace(/[:.]/g, "-"));
  mkdirSync(path, { recursive: true });
  return path;
}
