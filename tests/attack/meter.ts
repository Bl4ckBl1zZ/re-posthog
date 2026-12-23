// The most memory that a process had since the last look, from the kernel.
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { createInterface } from "node:readline";

/** Only root may reset the peak of a process, so one shell of root does it. */
const SCRIPT = `while read -r pid; do
  echo $(awk '/^VmHWM|^VmRSS/ {print $2}' "/proc/$pid/status" 2>/dev/null)
  echo 5 > "/proc/$pid/clear_refs" 2>/dev/null
done`;

export class Meter {
  private readonly shell: ChildProcessWithoutNullStreams;
  private readonly waiting: ((line: string) => void)[] = [];

  constructor() {
    this.shell = spawn("sudo", ["sh", "-c", SCRIPT]);
    createInterface(this.shell.stdout).on("line", (line) => this.waiting.shift()?.(line));
  }

  /** In MB: the peak since the last call, and now. Undefined if the process is gone. */
  async look(pid: number | undefined): Promise<{ peak: number; now: number } | undefined> {
    const line = await new Promise<string>((resolve) => {
      this.waiting.push(resolve);
      this.shell.stdin.write(`${pid ?? 0}\n`);
    });
    const [peak, now] = line.split(" ").map((kilobytes) => Number(kilobytes) / 1024);
    return now === undefined ? undefined : { peak, now };
  }

  close() {
    this.shell.stdin.end();
  }
}
