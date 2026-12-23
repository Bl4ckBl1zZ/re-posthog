// Calls the AI wrappers of @posthog/ai like an application does, and says what each
// call must have left behind. Argument: settings as JSON.
import { tool } from "@langchain/core/tools";
import { ChatPromptTemplate } from "@langchain/core/prompts";
import { ChatOpenAI } from "@langchain/openai";
import { Anthropic } from "@posthog/ai/anthropic";
import { LangChainCallbackHandler } from "@posthog/ai/langchain";
import { OpenAI } from "@posthog/ai/openai";
import { withTracing } from "@posthog/ai/vercel";
import { createOpenAI } from "@ai-sdk/openai-3";
import { generateText, stepCountIs, streamText, tool as tool6 } from "ai-6";
import { PostHog } from "posthog-node";
import { z } from "zod";
import { cases, image, large } from "./cases.mjs";

const settings = JSON.parse(process.argv[2]);
const { say, attempt, expect } = cases("node");
const posthog = new PostHog(settings.token, { host: settings.host, flushInterval: 500 });
const about = (trace) => ({
  posthogDistinctId: "ai-user", posthogTraceId: trace, posthogProperties: { case: trace, $ai_session_id: "s-node" },
  posthogGroups: { company: "acme" },
});
const user = (content) => [{ role: "system", content: "Be brief" }, { role: "user", content }];
const read = async (stream) => { for await (const _ of stream); };
const parameters = { type: "object", properties: { place: { type: "string" } }, required: ["place"] };

// OpenAI
const openai = new OpenAI({ apiKey: "none", baseURL: `${settings.models}/v1`, posthog, maxRetries: 0 });
const model = "gpt-4o-mini";
const chat = (trace, more = {}) => openai.chat.completions.create({ model, messages: user("Hello"), ...about(trace), ...more });
await chat("chat", { temperature: 0.5, max_tokens: 100 });
expect.openai("chat", { $ai_model_parameters: { temperature: 0.5, max_tokens: 100 } });
// The wrapper sends no tokens unless the application asks the model for them.
const stream = { stream: true, stream_options: { include_usage: true } };
await read(await chat("chat-stream", stream));
expect.openai("chat-stream", { $ai_stream: true });
const tools = [{ type: "function", function: { name: "weather", description: "The weather", parameters } }];
await chat("chat-tools", { tools });
expect.openai("chat-tools", {}, { tool: true });
await read(await chat("chat-tools-stream", { tools, ...stream }));
expect.openai("chat-tools-stream", { $ai_stream: true }, { tool: true });
await chat("chat-image", { messages: user([{ type: "text", text: "What is this?" }, { type: "image_url", image_url: { url: image } }]) });
expect.openai("chat-image", {}, { image: true });
await chat("chat-large", { messages: user(large) });
expect.openai("chat-large", {}, { large: true });
await chat("chat-private", { posthogPrivacyMode: true });
expect.openai("chat-private", { $ai_input: null, $ai_output_choices: null }, { silent: true });
await attempt(() => chat("chat-error", { model: "missing" }));
expect.error("chat-error");
await openai.responses.create({ model, input: "Hello", instructions: "Be brief", ...about("responses") });
expect.openai("responses");
await read(await openai.responses.create({ model, input: "Hello", stream: true, ...about("responses-stream") }));
expect.openai("responses-stream", { $ai_stream: true });
await openai.embeddings.create({ model: "text-embedding-3-small", input: "Hello", ...about("embedding") });
expect.embedding("embedding");

// Anthropic
const anthropic = new Anthropic({ apiKey: "none", baseURL: settings.models, posthog, maxRetries: 0 });
const message = (trace, more = {}) => anthropic.messages.create({
  model: "claude-sonnet-4-5", max_tokens: 100, system: "Be brief", messages: [{ role: "user", content: "Hello" }], ...about(trace), ...more,
});
const claudeTools = [{ name: "weather", description: "The weather", input_schema: parameters }];
await message("claude");
expect.anthropic("claude");
await read(await message("claude-stream", { stream: true }));
expect.anthropic("claude-stream", { $ai_stream: true });
await message("claude-tools", { tools: claudeTools });
expect.anthropic("claude-tools", {}, { tool: true });
await read(await message("claude-tools-stream", { tools: claudeTools, stream: true }));
expect.anthropic("claude-tools-stream", { $ai_stream: true }, { tool: true });
const source = { type: "base64", media_type: "image/png", data: image.split(",")[1] };
await message("claude-image", { messages: [{ role: "user", content: [{ type: "image", source }, { type: "text", text: "What is this?" }] }] });
expect.anthropic("claude-image", {}, { image: true });
await attempt(() => message("claude-error", { model: "missing" }));
expect.error("claude-error");

// LangChain
const handler = (trace) => new LangChainCallbackHandler({
  client: posthog, distinctId: "ai-user", traceId: trace, properties: { case: trace, $ai_session_id: "s-node" }, groups: { company: "acme" },
});
const langchain = (more = {}) => new ChatOpenAI({ apiKey: "none", model, maxRetries: 0, configuration: { baseURL: `${settings.models}/v1` }, ...more });
const prompt = ChatPromptTemplate.fromMessages([["system", "Be brief"], ["user", "{question}"]]);
await prompt.pipe(langchain()).invoke({ question: "Hello" }, { callbacks: [handler("langchain")] });
expect.openai("langchain");
expect.trace("langchain");
await read(await prompt.pipe(langchain({ streaming: true })).stream({ question: "Hello" }, { callbacks: [handler("langchain-stream")] }));
expect.openai("langchain-stream");
expect.trace("langchain-stream");
const weather = tool(async () => "Rain", { name: "weather", description: "The weather", schema: z.object({ place: z.string() }) });
await langchain().bindTools([weather]).invoke("Hello", { callbacks: [handler("langchain-tools")] });
expect.openai("langchain-tools", {}, { tool: true });
await weather.invoke({ place: "Berlin" }, { callbacks: [handler("langchain-tool-run")] });
await attempt(() => prompt.pipe(langchain({ model: "missing" })).invoke({ question: "Hello" }, { callbacks: [handler("langchain-error")] }));
expect.error("langchain-error");

// Vercel AI, version 6
const vercel = createOpenAI({ apiKey: "none", baseURL: `${settings.models}/v1` });
const traced = (trace, name = model) => withTracing(vercel(name), posthog, about(trace));
await generateText({ model: traced("vercel"), system: "Be brief", prompt: "Hello" });
expect.openai("vercel");
await read(streamText({ model: traced("vercel-stream"), prompt: "Hello" }).textStream);
expect.openai("vercel-stream");
await generateText({
  model: withTracing(vercel.chat(model), posthog, about("vercel-tools")), prompt: "Hello", stopWhen: stepCountIs(1),
  tools: { weather: tool6({ description: "The weather", inputSchema: z.object({ place: z.string() }), execute: async () => "Rain" }) },
});
expect.openai("vercel-tools", {}, { tool: true });
await generateText({ model: traced("vercel-image"), messages: [{ role: "user", content: [{ type: "text", text: "What is this?" }, { type: "image", image }] }] });
expect.openai("vercel-image", {}, { image: true });
await attempt(() => generateText({ model: traced("vercel-error", "missing"), prompt: "Hello", maxRetries: 0 }));
expect.error("vercel-error");

await posthog.shutdown();
say({ done: true });
