"""Sends spans of the OpenTelemetry instrumentations of OpenAI and Anthropic with
PostHog's span processor. Argument: settings as JSON."""

import json
import os
import sys

# The instrumentations leave out what was said unless told otherwise.
os.environ["OTEL_SEMCONV_STABILITY_OPT_IN"] = "gen_ai_latest_experimental"
os.environ["OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT"] = "span_only"

import cases as expect
from cases import IMAGE, attempt, say
from opentelemetry import trace
from opentelemetry.instrumentation.anthropic import AnthropicInstrumentor
from opentelemetry.instrumentation.openai_v2 import OpenAIInstrumentor
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import SpanProcessor, TracerProvider
from posthog.ai.otel import PostHogSpanProcessor

settings = json.loads(sys.argv[1])
name = ""


class Mark(SpanProcessor):
    """Marks the spans of a case."""

    def on_start(self, span, parent_context=None):
        span.set_attribute("case", name)


provider = TracerProvider(resource=Resource({"service.name": "otel-python", "posthog.distinct_id": "ai-user"}))
provider.add_span_processor(Mark())
provider.add_span_processor(PostHogSpanProcessor(api_key=settings["token"], host=settings["host"]))
trace.set_tracer_provider(provider)
OpenAIInstrumentor().instrument()
AnthropicInstrumentor().instrument()

import anthropic  # noqa: E402
import openai  # noqa: E402

PARAMETERS = {"type": "object", "properties": {"place": {"type": "string"}}, "required": ["place"]}
client = openai.OpenAI(api_key="none", base_url=f"{settings['models']}/v1", max_retries=0)
claude = anthropic.Anthropic(api_key="none", base_url=settings["models"], max_retries=0)


def chat(case, content="Hello", **more):
    global name
    name = case
    messages = [{"role": "system", "content": "Be brief"}, {"role": "user", "content": content}]
    return client.chat.completions.create(**{"model": "gpt-4o-mini", "messages": messages, **more})


def message(case, **more):
    global name
    name = case
    return claude.messages.create(
        model="claude-sonnet-4-5", max_tokens=100, messages=[{"role": "user", "content": "Hello"}], **more)


# As in otel.mjs: PostHog counts the cache twice here.
CACHED = {"$ai_input_tokens": 600, "$ai_total_cost_usd": 0.003735}
# This instrumentation does not say what came from the cache, and leaves out pictures.
WHOLE = {"$ai_cache_read_input_tokens": None, "$ai_input_cost_usd": 0.00015, "$ai_total_cost_usd": 0.00018}


def read(stream):
    for _ in stream:
        pass


chat("chat")
expect.openai("chat", WHOLE)
read(chat("chat-stream", stream=True, stream_options={"include_usage": True}))
expect.openai("chat-stream", WHOLE)
chat("chat-tools", tools=[{"type": "function", "function": {"name": "weather", "parameters": PARAMETERS}}])
expect.openai("chat-tools", WHOLE, tool=True)
chat("chat-image", [{"type": "text", "text": "What is this?"}, {"type": "image_url", "image_url": {"url": IMAGE}}])
expect.openai("chat-image", WHOLE, silent=True)
attempt(lambda: chat("chat-error", model="missing"))
expect.error("chat-error")
message("claude")
expect.anthropic("claude", CACHED)
read(message("claude-stream", stream=True))
# The instrumentation adds the first count of a stream to the last.
expect.anthropic("claude-stream", {**CACHED, "$ai_output_tokens": 51, "$ai_total_cost_usd": 0.00375})
message("claude-tools", tools=[{"name": "weather", "input_schema": PARAMETERS}])
expect.anthropic("claude-tools", CACHED, tool=True)
provider.shutdown()
say(done=True)
