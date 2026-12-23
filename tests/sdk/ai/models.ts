// A stand-in for the APIs of OpenAI and Anthropic, with fixed answers and usage.
import { createServer, type ServerResponse } from "node:http";

type Json = Record<string, any>;

export const ANSWER = "Grüße 😀 from the stand-in";
const CALL = { place: "Berlin" };

const chatUsage = {
  prompt_tokens: 1000, completion_tokens: 50, total_tokens: 1050,
  prompt_tokens_details: { cached_tokens: 200, audio_tokens: 0 },
  completion_tokens_details: { reasoning_tokens: 10, audio_tokens: 0, accepted_prediction_tokens: 0, rejected_prediction_tokens: 0 },
};
const responseUsage = {
  input_tokens: 1000, output_tokens: 50, total_tokens: 1050,
  input_tokens_details: { cached_tokens: 200 }, output_tokens_details: { reasoning_tokens: 10 },
};
// Anthropic does not count what the cache holds in input_tokens.
const messageUsage = { input_tokens: 100, cache_read_input_tokens: 200, cache_creation_input_tokens: 300, output_tokens: 50 };

/** Splits in the middle of a word, like a model does. */
const pieces = (text: string) => [...text.matchAll(/.{1,5}/gsu)].map(([piece]) => piece);

function stream(response: ServerResponse, events: { name?: string; data: Json | string }[]) {
  response.writeHead(200, { "content-type": "text/event-stream" });
  for (const { name, data } of events) {
    if (name) response.write(`event: ${name}\n`);
    response.write(`data: ${typeof data === "string" ? data : JSON.stringify(data)}\n\n`);
  }
  response.end();
}

function chat(body: Json, response: ServerResponse) {
  const base = { id: "chatcmpl-1", created: 1_700_000_000, model: body.model, service_tier: "default", system_fingerprint: "fp_1" };
  const tool = body.tools?.length > 0 && !body.messages.some((message: Json) => message.role === "tool");
  const call = { id: "call_1", type: "function", function: { name: "weather", arguments: JSON.stringify(CALL) } };
  const finish = tool ? "tool_calls" : "stop";
  if (!body.stream) {
    const message = { role: "assistant", content: tool ? null : ANSWER, refusal: null, ...(tool && { tool_calls: [call] }) };
    json(response, { ...base, object: "chat.completion", choices: [{ index: 0, message, finish_reason: finish, logprobs: null }], usage: chatUsage });
    return;
  }
  const chunk = (delta: Json, finish_reason: string | null = null) => ({
    data: { ...base, object: "chat.completion.chunk", choices: [{ index: 0, delta, finish_reason, logprobs: null }] },
  });
  const deltas = tool
    ? [
        { tool_calls: [{ index: 0, id: "call_1", type: "function", function: { name: "weather", arguments: "" } }] },
        ...pieces(JSON.stringify(CALL)).map((text) => ({ tool_calls: [{ index: 0, function: { arguments: text } }] })),
      ]
    : pieces(ANSWER).map((content) => ({ content }));
  stream(response, [
    chunk({ role: "assistant", content: tool ? null : "" }),
    ...deltas.map((delta) => chunk(delta)),
    chunk({}, finish),
    ...(body.stream_options?.include_usage ? [{ data: { ...base, object: "chat.completion.chunk", choices: [], usage: chatUsage } }] : []),
    { data: "[DONE]" },
  ]);
}

function responses(body: Json, response: ServerResponse) {
  const part = { type: "output_text", text: ANSWER, annotations: [], logprobs: [] };
  const item = { id: "msg_1", type: "message", status: "completed", role: "assistant", content: [part] };
  const full = {
    id: "resp_1", object: "response", created_at: 1_700_000_000, status: "completed", model: body.model, output: [item],
    error: null, incomplete_details: null, instructions: null, metadata: {}, parallel_tool_calls: true, temperature: 1, top_p: 1,
    tool_choice: "auto", tools: [], max_output_tokens: null, previous_response_id: null, reasoning: { effort: null, summary: null },
    store: true, text: { format: { type: "text" } }, truncation: "disabled", user: null, service_tier: "default", usage: responseUsage,
  };
  if (!body.stream) return json(response, full);
  const at = { item_id: "msg_1", output_index: 0, content_index: 0 };
  const events: Json[] = [
    { type: "response.created", response: { ...full, status: "in_progress", output: [], usage: null } },
    { type: "response.output_item.added", output_index: 0, item: { ...item, status: "in_progress", content: [] } },
    { type: "response.content_part.added", ...at, part: { ...part, text: "" } },
    ...pieces(ANSWER).map((delta) => ({ type: "response.output_text.delta", ...at, delta, logprobs: [] })),
    { type: "response.output_text.done", ...at, text: ANSWER, logprobs: [] },
    { type: "response.content_part.done", ...at, part },
    { type: "response.output_item.done", output_index: 0, item },
    { type: "response.completed", response: full },
  ];
  stream(response, events.map((event, index) => ({ name: event.type, data: { ...event, sequence_number: index } })));
}

function embeddings(body: Json, response: ServerResponse) {
  const vector = [0.25, -0.5, 0.125];
  const embedding = body.encoding_format === "base64" ? Buffer.from(new Float32Array(vector).buffer).toString("base64") : vector;
  json(response, { object: "list", model: body.model, data: [{ object: "embedding", index: 0, embedding }], usage: { prompt_tokens: 1000, total_tokens: 1000 } });
}

function messages(body: Json, response: ServerResponse) {
  const results = body.messages.some((message: Json) => Array.isArray(message.content) && message.content.some((part: Json) => part.type === "tool_result"));
  const tool = body.tools?.length > 0 && !results;
  const block = tool ? { type: "tool_use", id: "toolu_1", name: "weather", input: CALL } : { type: "text", text: ANSWER, citations: null };
  const base = { id: "msg_1", type: "message", role: "assistant", model: body.model, stop_sequence: null };
  const stop_reason = tool ? "tool_use" : "end_turn";
  if (!body.stream) return json(response, { ...base, content: [block], stop_reason, usage: messageUsage });
  const deltas = tool
    ? pieces(JSON.stringify(CALL)).map((partial_json) => ({ type: "input_json_delta", partial_json }))
    : pieces(ANSWER).map((text) => ({ type: "text_delta", text }));
  const events: Json[] = [
    { type: "message_start", message: { ...base, content: [], stop_reason: null, usage: { ...messageUsage, output_tokens: 1 } } },
    { type: "content_block_start", index: 0, content_block: tool ? { ...block, input: {} } : { type: "text", text: "" } },
    { type: "ping" },
    ...deltas.map((delta) => ({ type: "content_block_delta", index: 0, delta })),
    { type: "content_block_stop", index: 0 },
    { type: "message_delta", delta: { stop_reason, stop_sequence: null }, usage: { output_tokens: 50 } },
    { type: "message_stop" },
  ];
  stream(response, events.map((event) => ({ name: event.type, data: event })));
}

function json(response: ServerResponse, body: Json, status = 200) {
  response.writeHead(status, { "content-type": "application/json", "x-request-id": "req_1" });
  response.end(JSON.stringify(body));
}

const PATHS: Record<string, (body: Json, response: ServerResponse) => void> = {
  "/v1/chat/completions": chat,
  "/v1/responses": responses,
  "/v1/embeddings": embeddings,
  "/v1/messages": messages,
};

export function models(port: number) {
  const server = createServer(async (request, response) => {
    const parts: Buffer[] = [];
    for await (const part of request) parts.push(part);
    const answer = PATHS[new URL(request.url ?? "/", "http://models").pathname];
    const body = JSON.parse(Buffer.concat(parts).toString() || "{}");
    if (!answer) return json(response, { error: { message: `no ${request.url}` } }, 404);
    // A model that does not exist, which the clients must not try again.
    if (String(body.model).startsWith("missing")) {
      return json(response, { type: "error", error: { type: "invalid_request_error", message: "The model is missing", code: "model_not_found", param: null } }, 400);
    }
    answer(body, response);
  });
  server.listen(port, "127.0.0.1");
  return { url: `http://127.0.0.1:${port}`, close: () => { server.closeAllConnections(); server.close(); } };
}
