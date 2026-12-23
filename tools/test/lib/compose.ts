// The product as people run it: the real image and deploy/compose.yml with its limits,
// networks and settings. Has what the generator, the checker and the sampler need.
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { LANE, LANE_DIR, port, run, SERVICES, until, type Running, type Service, type Usage } from "./stack.ts";

const project = `${LANE}-soak`;
const dir = join(LANE_DIR, "soak");
const name = (service: Service) => `${project}-${service}-1`;
const quiet = (command: string, args: string[]) => run(command, args).catch(() => "");
// The firewall of the distro lets containers reach each other only in 10.210.0.0/15, see
// tools/dev/rewrite-net. Docker gives out 10.210, and 10.211.0 is its bridge. From 100 to 199.
const net = `10.211.${Math.floor(port(0) / 100) - 100}`;
/** This machine, as the containers see it. A firewall can be in between. */
export const GATEWAY = `${net}.1`;
/** Of the other side of destinations. Private, so the app has to be told that it may call it. */
const STANDIN = `${net}.200`;
const standin = `${project}-standin`;

export class ComposeStack implements Running {
  readonly directUrl = `http://127.0.0.1:${port(0)}`;
  private hasGate = false;
  private paths: Partial<Record<Service, string>> = {};
  private pids: Partial<Record<Service, number>> = {};
  private kills = new Map<Service, { last: number; before: number }>();

  static async start(image: string, env: Record<string, string> = {}): Promise<ComposeStack> {
    await ComposeStack.clean();
    const stack = new ComposeStack();
    try {
      await stack.create(image, env);
    } catch (error) {
      console.error(await stack.logs("app", 30));
      await ComposeStack.clean();
      throw error;
    }
    return stack;
  }

  static async clean(): Promise<void> {
    await quiet("docker", ["rm", "-f", standin]);
    if (!existsSync(dir)) return;
    await compose("down", "-v", "--timeout", "10").catch((error) => console.error(String(error)));
    // The backup folder belongs to root.
    await run("sudo", ["rm", "-rf", "--one-file-system", dir]);
  }

  /** Other settings of the app than those of the compose file. Starts it again. */
  async setApp(environment: Record<string, string>) {
    const file = join(dir, "override.json");
    const override = JSON.parse(readFileSync(file, "utf8"));
    override.services.app.environment = environment;
    writeFileSync(file, JSON.stringify(override));
    await compose("up", "-d");
    await this.look("app");
    await this.ready("app", 120);
  }

  /** Another version of the app on the same data. The old one is stopped before, as somebody does it by hand. */
  async updateApp(image: string) {
    await compose("stop", "app");
    const file = join(dir, "override.json");
    const override = JSON.parse(readFileSync(file, "utf8"));
    override.services.app.image = image;
    writeFileSync(file, JSON.stringify(override));
    await compose("up", "-d");
    await this.look("app");
  }

  /** The app with nothing on its disk, also nothing that it cannot get past. The databases stay. */
  async emptyApp() {
    await compose("rm", "--stop", "--force", "app");
    await run("docker", ["volume", "rm", "-f", `${project}_app-data`]);
    await compose("up", "-d");
    // Without this it takes no events, as somebody could have lost the volume.
    await until("the app gives up the old log", 60, () => run("docker", ["exec", name("app"), "/analytics", "log", "accept"]).then(() => true, () => false));
    await this.restart("app");
    await this.ready("app", 120);
  }

  /** Commands of a page of the docs, as somebody types them in the folder of the compose file: with a terminal. */
  async typed(commands: string): Promise<string> {
    const file = join(dir, "typed.sh");
    writeFileSync(file, `cd '${dir}'\nexport COMPOSE_PROJECT_NAME='${project}' COMPOSE_FILE=compose.yml:override.json\nset -e\n${commands}\n`);
    // Errors are in the text too, as a terminal has only one stream.
    const text = (await run("script", ["-qc", `bash '${file}'; echo "ended with $?"`, "/dev/null"])).replaceAll("\r", "").trimEnd();
    await this.look("app");
    if (!text.endsWith("ended with 0")) throw new Error(text.slice(-1000));
    return text.slice(0, -"ended with 0".length);
  }

  /** In the network of the app, where this machine can reach it without the port that is published. */
  async address(service: Service): Promise<string> {
    const text = await run("docker", ["inspect", "-f", `{{with index .NetworkSettings.Networks "${project}_web"}}{{.IPAddress}}{{end}}`, name(service)]);
    return text.trim();
  }

  /** On this machine. */
  pid = (service: Service): number | undefined => this.pids[service];

  /** What it may use. */
  limitMb = (service: Service): number => Number(this.read(service, "memory.max")) / 2 ** 20;

  private async create(image: string, env: Record<string, string>) {
    mkdirSync(join(dir, "backups"), { recursive: true });
    writeFileSync(join(dir, "compose.yml"), readFileSync("deploy/compose.yml"));
    const secret = () => randomBytes(24).toString("hex");
    const settings = {
      ANALYTICS_IMAGE: image,
      PUBLIC_URL: this.directUrl,
      HTTP_BIND: `127.0.0.1:${port(0)}`,
      TRUSTED_PROXIES: "0",
      SECRET_KEY: randomBytes(32).toString("base64"),
      POSTGRES_PASSWORD: secret(),
      CLICKHOUSE_PASSWORD: secret(),
      CLICKHOUSE_READ_PASSWORD: secret(),
      ALLOWED_PRIVATE_HOSTS: STANDIN,
      BACKUP_DIR: join(dir, "backups"),
      ...env,
    };
    const save = (more: Record<string, string> = {}) => {
      const lines = Object.entries({ ...settings, ...more }).map(([key, value]) => `${key}=${value}`);
      writeFileSync(join(dir, ".env"), lines.join("\n"), { mode: 0o600 });
    };
    save();
    writeFileSync(join(dir, "override.json"), "{}");
    // The gate in front of the app is optional.
    const services = (await compose("config", "--services")).trim().split("\n");
    this.hasGate = services.includes("gate");
    if (this.hasGate) save({ TRUSTED_PROXIES: "1", ...env });
    // Two CPUs, as the smallest server that is supported.
    const labels = { job: "rewrite", lane: LANE };
    const each = (more: object) => ({ labels, ...more });
    const override = {
      services: Object.fromEntries(services.map((service) => [service, each({ cpus: 2 })])),
      networks: { web: each({ ipam: { config: [{ subnet: `${net}.0/24`, gateway: GATEWAY }] } }), data: each({}) },
      volumes: Object.fromEntries(["app-data", "postgres-data", "clickhouse-data"].map((volume) => [volume, each({})])),
    };
    writeFileSync(join(dir, "override.json"), JSON.stringify(override));
    await compose("up", "-d");
    for (const service of SERVICES) await this.look(service);
    for (const service of SERVICES) await this.ready(service, 180);
    // For seed.ts. Far above the ids that the product gives, so they never meet.
    await this.sql("CREATE SEQUENCE test_ids START 1000000;");
  }

  /** Runs a script of this folder next to the app, on port 8080. */
  async runStandin(folder: string, file: string): Promise<string> {
    const image = readFileSync("Dockerfile", "utf8").match(/node:\S+@sha256:\w+/)?.[0] ?? "";
    await run("docker", ["run", "-d", "--name", standin, "--label", "job=rewrite", "--label", `lane=${LANE}`,
      "--network", `${project}_web`, "--ip", STANDIN, "--memory", "256m", "--read-only", "--cap-drop", "ALL", "--user", "65532",
      "-v", `${join(process.cwd(), folder)}:/standin:ro`, image, "node", `/standin/${file}`]);
    const url = `http://${STANDIN}:8080`;
    await until("the stand-in is ready", 60, async () => (await fetch(`${url}/received`, { signal: AbortSignal.timeout(2000) })).ok);
    return url;
  }

  /** The process and its control group, which change with a restart. */
  private async look(service: Service) {
    const [id, pid] = (await run("docker", ["inspect", "-f", "{{.Id}} {{.State.Pid}}", name(service)])).trim().split(" ");
    this.paths[service] = `/sys/fs/cgroup/system.slice/docker-${id}.scope`;
    this.pids[service] = Number(pid);
  }

  async healthy(service: Service): Promise<boolean> {
    if (service === "app") return (await fetch(`${this.directUrl}/_ready`, { signal: AbortSignal.timeout(2000) })).ok;
    const test = service === "postgres"
      ? ["pg_isready", "-q", "-h", "127.0.0.1", "-U", "analytics"]
      : ["sh", "-c", "grep -q clickhouse /proc/1/comm && wget -q -O /dev/null http://127.0.0.1:8123/ping"];
    await run("docker", ["exec", name(service), ...test]);
    return true;
  }

  ready(service: Service, seconds: number) {
    return until(`${service} is ready`, seconds, () => this.healthy(service));
  }

  /** As an update or a restart of the machine does it. */
  async restart(service: Service) {
    await run("docker", ["restart", name(service)]);
    await this.look(service);
  }

  /** As when the kernel kills it for lack of memory. */
  async kill(service: Service) {
    await run("docker", ["kill", "-s", "KILL", name(service)]);
    await run("docker", ["start", name(service)]);
    await this.look(service);
  }

  async running(service: Service): Promise<boolean> {
    return (await run("docker", ["inspect", "-f", "{{.State.Running}}", name(service)])).trim() === "true";
  }

  /** How often Docker had to start it again because it ended by itself. */
  async crashes(service: Service): Promise<number> {
    return Number(await run("docker", ["inspect", "-f", "{{.RestartCount}}", name(service)]));
  }

  /** The container in front of the app, if there is one. Nobody restarts it here, so it must never stop. */
  async gate(): Promise<{ isRunning: boolean; restarts: number; memoryMb: number } | undefined> {
    if (!this.hasGate) return undefined;
    const format = "{{.Id}} {{.State.Running}} {{.RestartCount}}";
    const [id, isRunning, restarts] = (await run("docker", ["inspect", "-f", format, `${project}-gate-1`])).trim().split(" ");
    const path = `/sys/fs/cgroup/system.slice/docker-${id}.scope/memory.stat`;
    const memory = existsSync(path) ? Number(readFileSync(path, "utf8").match(/^anon (\d+)/m)?.[1] ?? 0) : 0;
    return { isRunning: isRunning === "true", restarts: Number(restarts), memoryMb: memory / 2 ** 20 };
  }

  sql = (text: string) =>
    run("docker", ["exec", "-i", name("postgres"), "psql", "-qAt", "-v", "ON_ERROR_STOP=1", "-U", "analytics", "-d", "analytics"], text);

  clickhouse = (text: string) =>
    run("docker", ["exec", "-i", name("clickhouse"), "sh", "-c", 'clickhouse-client --user analytics --password "$CLICKHOUSE_PASSWORD"'], text);

  logs = async (service: Service, lines = 200): Promise<string> => {
    // Both streams.
    const text = await quiet("sh", ["-c", `docker logs --tail ${lines} ${name(service)} 2>&1`]);
    return text;
  };

  private read(service: Service, file: string): string {
    try {
      return readFileSync(join(this.paths[service] ?? "", file), "utf8");
    } catch {
      return "";
    }
  }

  usage(service: Service): Usage {
    const field = (text: string, key: string) => Number(text.match(new RegExp(`^${key} (\\d+)`, "m"))?.[1] ?? 0);
    const written = [...this.read(service, "io.stat").matchAll(/wbytes=(\d+)/g)].map((match) => Number(match[1]));
    // The counter begins again with each start.
    const kills = this.kills.get(service) ?? { last: 0, before: 0 };
    const now = field(this.read(service, "memory.events"), "oom_kill");
    this.kills.set(service, now < kills.last ? { last: now, before: kills.before + kills.last } : { ...kills, last: now });
    return {
      cpuSeconds: field(this.read(service, "cpu.stat"), "usage_usec") / 1e6,
      memoryMb: Number(this.read(service, "memory.current")) / 2 ** 20,
      anonymousMb: field(this.read(service, "memory.stat"), "anon") / 2 ** 20,
      writtenMb: Math.max(0, ...written) / 2 ** 20,
    };
  }

  /** What the kernel cannot take back: of the program, and its own, such as for sockets. */
  heldMb(service: Service): { all: number; sockets: number } {
    const text = this.read(service, "memory.stat");
    const field = (key: string) => Number(text.match(new RegExp(`^${key} (\\d+)`, "m"))?.[1] ?? 0) / 2 ** 20;
    // `kernel` has the slabs and page tables, but not the data of sockets.
    return { all: field("anon") + field("kernel") - field("slab_reclaimable") + field("sock"), sockets: field("sock") };
  }

  /** Of the service that waits longest. */
  pressure(kind: "cpu" | "memory" | "io"): number {
    const values = SERVICES.map((service) => Number(this.read(service, `${kind}.pressure`).match(/some avg10=([\d.]+)/)?.[1] ?? 0));
    return Math.max(...values);
  }

  outOfMemoryKills = () => [...this.kills.values()].reduce((sum, { last, before }) => sum + last + before, 0);

  /** Undefined while the service is down. */
  async openFiles(service: Service): Promise<number | undefined> {
    const list = await quiet("sudo", ["ls", `/proc/${this.pids[service]}/fd`]);
    return list.split("\n").filter(Boolean).length || undefined;
  }

  async diskMb(service: Service, folder = ""): Promise<number> {
    const volume = (await quiet("docker", ["volume", "inspect", "-f", "{{.Mountpoint}}", `${project}_${service}-data`])).trim();
    const text = await quiet("sudo", ["du", "-sm", join(volume, folder)]);
    return Number(text.split("\t")[0] || 0);
  }
}

const compose = (...args: string[]) =>
  run("docker", ["compose", "--progress", "quiet", "-p", project, "--project-directory", dir,
    "-f", join(dir, "compose.yml"), "-f", join(dir, "override.json"), ...args]);
