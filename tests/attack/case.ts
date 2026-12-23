// What a file in `cases` gets and gives. One case is about one thing that the general shapes do not find.
import type { ComposeStack } from "../../tools/test/lib/compose.ts";
import type { Client } from "./client.ts";
import type { World } from "./world.ts";

export interface Setting {
  stack: ComposeStack;
  client: Client;
  /** A project with one of each kind of thing. `world.team.token` is its public token. */
  world: World;
  /** The app reaches this machine at `host`, unless a firewall is in between. Only this port is free for a case. */
  host: string;
  port: number;
  /** In MB: the most memory of the app since the last call, and now. Undefined if it is gone. */
  look(): Promise<{ peak: number; now: number } | undefined>;
  quick: boolean;
}

export interface Case {
  name: string;
  /** Throws, or gives back what is wrong and what to put into the report. Closes what it opened. */
  run(setting: Setting): Promise<{ problems: string[]; facts: [string, string | number][] }>;
}
