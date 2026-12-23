// All routes of the server, from its own OpenAPI document and the lists of crates/api/tests/routes.rs, whose
// test fails if a route is in neither.
import { readFileSync } from "node:fs";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type Schema = Record<string, any>;

export interface Route {
  /** `GET /api/projects/{team_id}/persons` */
  name: string;
  method: string;
  path: string;
  body?: Schema;
  /** Of the query string. */
  parameters: string[];
  /** The token of a project is enough. */
  isPublic: boolean;
}

export class Routes {
  readonly all: Route[] = [];
  private readonly doc: Schema;

  constructor(doc: Schema) {
    this.doc = doc;
    for (const [path, methods] of Object.entries<Schema>(doc.paths)) {
      for (const [method, operation] of Object.entries<Schema>(methods)) {
        const body = operation.requestBody?.content?.["application/json"]?.schema;
        const parameters = (operation.parameters ?? []).filter((it: Schema) => it.in === "query").map((it: Schema) => it.name);
        this.add(method.toUpperCase(), path, false, body, parameters);
      }
    }
    const source = readFileSync("crates/api/tests/routes.rs", "utf8");
    for (const [list, isPublic] of [["HIDDEN", false], ["BY_TOKEN", true], ["BY_KEY", false], ["MCP", false], ["OPEN", true]] as const) {
      const text = source.match(new RegExp(`const ${list}: .*?;\\n`, "s"))?.[0] ?? "";
      // The type before the `=` has no route in it.
      const names = [...text.matchAll(/"([A-Z]+) (\/[^"]*)"/g)];
      if (names.length === 0) throw new Error(`crates/api/tests/routes.rs has no list ${list} any more`);
      // Those of shared pages only work with the slash that the list leaves out.
      for (const [, method, path] of names) this.add(method, path.startsWith("/api/shared/") ? `${path}/` : path, isPublic);
    }
  }

  private add(method: string, path: string, isPublic: boolean, body?: Schema, parameters: string[] = []) {
    this.all.push({ name: `${method} ${path}`, method, path, body, parameters, isPublic });
  }

  /** A body that fits, or one that is as large as `size` allows in the places that the schema has. */
  example(schema: Schema | undefined, size: "small" | "lists" | "texts" | "deep", depth = 0): Json {
    if (!schema || depth > 6) return size === "small" ? {} : hostile(size);
    if (schema.$ref) return this.example(this.doc.components.schemas[schema.$ref.split("/").at(-1)], size, depth + 1);
    if (schema.enum) return schema.enum[0];
    const choices = schema.oneOf ?? schema.anyOf;
    if (choices) return this.example(choices.find((it: Schema) => it.type !== "null"), size, depth + 1);
    if (schema.allOf) return Object.assign({}, ...schema.allOf.map((it: Schema) => this.example(it, size, depth + 1)));
    const type = Array.isArray(schema.type) ? schema.type.find((it: string) => it !== "null") : schema.type;
    if (type === "string") {
      if (schema.format === "uuid") return "00000000-0000-0000-0000-000000000000";
      if (schema.format === "date-time") return "2026-01-01T00:00:00Z";
      return size === "texts" ? "x".repeat(300_000) : "x";
    }
    if (type === "integer" || type === "number") return size === "small" ? 1 : 2 ** 31 - 1;
    if (type === "boolean") return true;
    if (type === "array") {
      const item = this.example(schema.items, "small", depth + 1);
      const length = size === "lists" ? Math.min(100_000, Math.floor(600_000 / (JSON.stringify(item).length + 1))) : 1;
      return Array.from({ length }, () => item);
    }
    if (!schema.properties) return size === "small" ? {} : hostile(size);
    const names = Object.keys(schema.properties).filter((name) => size !== "small" || schema.required?.includes(name));
    return Object.fromEntries(names.map((name) => [name, this.example(schema.properties[name], size, depth + 1)]));
  }
}

/** For places that take anything. */
function hostile(size: "lists" | "texts" | "deep"): Json {
  if (size === "texts") return { a: "x".repeat(300_000) };
  if (size === "lists") return { values: Array.from({ length: 100_000 }, () => 0) };
  let inner: Json = {};
  for (let depth = 0; depth < 90; depth++) inner = depth % 2 ? [inner] : { type: "AND", values: inner };
  return inner;
}
