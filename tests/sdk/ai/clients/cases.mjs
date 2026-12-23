// What a call must have left behind in the events. The numbers follow from the usage in
// models.ts and the public prices of the models. clients/cases.py has the same.
import { writeSync } from "node:fs";

export const image = `data:image/png;base64,${"iVBORw0KGgoAAAANSUhEUg".repeat(10_000)}`;
export const large = "Many words 😀 ".repeat(100_000);

export function say(line) {
  const text = Buffer.from(`${JSON.stringify(line)}\n`);
  for (let at = 0; at < text.length; ) at += writeSync(1, text, at);
}

export const attempt = async (work) => {
  try {
    await work();
  } catch {
    return;
  }
  throw new Error("the call to a missing model worked");
};

export function cases(session) {
  const one = (event, trace, properties, more = {}) => say({
    expect: { event, trace, properties: { ...(session && { $ai_session_id: `s-${session}` }), ...properties }, ...more },
  });
  const expect = {
    openai: (trace, properties = {}, more = {}) => one("$ai_generation", trace, {
      $ai_provider: "openai", $ai_model: "gpt-4o-mini", $ai_input_tokens: 1000, $ai_output_tokens: 50, $ai_cache_read_input_tokens: 200,
      $ai_input_cost_usd: 0.000135, $ai_output_cost_usd: 0.00003, $ai_total_cost_usd: 0.000165, ...properties,
    }, more),
    anthropic: (trace, properties = {}, more = {}) => one("$ai_generation", trace, {
      $ai_provider: "anthropic", $ai_model: "claude-sonnet-4-5", $ai_input_tokens: 100, $ai_output_tokens: 50,
      $ai_cache_read_input_tokens: 200, $ai_cache_creation_input_tokens: 300, $ai_total_cost_usd: 0.002235, ...properties,
    }, more),
    embedding: (trace) => one("$ai_embedding", trace, {
      $ai_provider: "openai", $ai_model: "text-embedding-3-small", $ai_input_tokens: 1000, $ai_total_cost_usd: 0.00002,
    }, { silent: true }),
    error: (trace) => one("$ai_generation", trace, { $ai_is_error: true }, { error: true, silent: true }),
    trace: (trace) => one("$ai_trace", trace, {}, { silent: true }),
  };
  return { say, attempt, expect };
}
