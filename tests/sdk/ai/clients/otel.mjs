// Sends spans of the Vercel AI SDK 7 with PostHog's span processor, and spans of its own
// with the plain exporter. Argument: settings as JSON.
import { createAnthropic } from "@ai-sdk/anthropic";
import { createOpenAI } from "@ai-sdk/openai";
import { OpenTelemetry } from "@ai-sdk/otel";
import { trace as api } from "@opentelemetry/api";
import { OTLPTraceExporter } from "@opentelemetry/exporter-trace-otlp-http";
import { resourceFromAttributes } from "@opentelemetry/resources";
import { BatchSpanProcessor, NodeTracerProvider } from "@opentelemetry/sdk-trace-node";
import { PostHogSpanProcessor } from "@posthog/ai/otel";
import { generateText, isStepCount, registerTelemetry, streamText, tool } from "ai";
import { z } from "zod";
import { cases, image, large } from "./cases.mjs";

const settings = JSON.parse(process.argv[2]);
const { say, attempt, expect } = cases("otel");
let name = "";
// Marks the spans of a case.
const mark = {
  onStart: (span) => span.setAttributes({ case: name, $ai_session_id: "s-otel" }),
  onEnd() {}, forceFlush: async () => {}, shutdown: async () => {},
};
const resource = resourceFromAttributes({ "service.name": "otel-node", "posthog.distinct_id": "ai-user" });
const provider = new NodeTracerProvider({ resource, spanProcessors: [mark, new PostHogSpanProcessor({ projectToken: settings.token, host: settings.host })] });
provider.register();
registerTelemetry(new OpenTelemetry());

const openai = createOpenAI({ apiKey: "none", baseURL: `${settings.models}/v1` });
const anthropic = createAnthropic({ apiKey: "none", baseURL: `${settings.models}/v1` });
const model = openai("gpt-4o-mini");
const system = { instructions: "Be brief" };
const tools = { weather: tool({ description: "The weather", inputSchema: z.object({ place: z.string() }), execute: async () => "Rain" }) };

name = "text";
await generateText({ model, ...system, prompt: "Hello" });
expect.openai("text");
name = "stream";
await streamText({ model, ...system, prompt: "Hello" }).text;
expect.openai("stream");
name = "tools";
await generateText({ model: openai.chat("gpt-4o-mini"), prompt: "Hello", tools, stopWhen: isStepCount(1) });
expect.openai("tools", {}, { tool: true });
name = "image";
await generateText({ model, messages: [{ role: "user", content: [{ type: "text", text: "What is this?" }, { type: "image", image }] }] });
expect.openai("image", {}, { image: true });
name = "large";
await generateText({ model, prompt: large });
expect.openai("large", {}, { large: true });
name = "claude";
await generateText({ model: anthropic("claude-sonnet-4-5"), ...system, prompt: "Hello" });
// OpenTelemetry counts what the cache holds in the input. PostHog adds the price of the
// cache on top all the same, and so do we.
expect.anthropic("claude", { $ai_input_tokens: 600, $ai_total_cost_usd: 0.003735 });
name = "error";
await attempt(() => generateText({ model: openai("missing"), prompt: "Hello", maxRetries: 0 }));
expect.error("error");
await provider.shutdown();
api.disable();

// Any other program that speaks OTLP
const plain = new NodeTracerProvider({
  resource,
  spanProcessors: [new BatchSpanProcessor(new OTLPTraceExporter({ url: `${settings.host}/i/v0/ai/otel`, headers: { authorization: `Bearer ${settings.token}` } }))],
});
const span = plain.getTracer("own").startSpan("chat gpt-4o-mini", {
  attributes: {
    case: "plain", $ai_session_id: "s-otel", "gen_ai.operation.name": "chat", "gen_ai.provider.name": "openai", "gen_ai.request.model": "gpt-4o-mini",
    "gen_ai.usage.input_tokens": 1000, "gen_ai.usage.output_tokens": 50, "gen_ai.usage.cache_read.input_tokens": 200,
    "gen_ai.input.messages": JSON.stringify([{ role: "user", parts: [{ type: "text", content: "Hello" }] }]),
    "gen_ai.output.messages": JSON.stringify([{ role: "assistant", parts: [{ type: "text", content: "Grüße 😀 from the stand-in" }], finish_reason: "stop" }]),
  },
});
span.end();
await plain.shutdown();
expect.openai("plain");
say({ done: true });
