"""What a call must have left behind in the events, like clients/cases.mjs."""

import json

IMAGE = "data:image/png;base64," + "iVBORw0KGgoAAAANSUhEUg" * 10_000
LARGE = "Many words 😀 " * 100_000


def say(**line):
    print(json.dumps(line), flush=True)


def one(event, trace, properties, **more):
    say(expect={"event": event, "trace": trace, "properties": properties, **more})


def openai(trace, properties=None, **more):
    one("$ai_generation", trace, {
        "$ai_provider": "openai", "$ai_model": "gpt-4o-mini", "$ai_input_tokens": 1000, "$ai_output_tokens": 50,
        "$ai_cache_read_input_tokens": 200, "$ai_input_cost_usd": 0.000135, "$ai_output_cost_usd": 0.00003,
        "$ai_total_cost_usd": 0.000165, **(properties or {}),
    }, **more)


def anthropic(trace, properties=None, **more):
    one("$ai_generation", trace, {
        "$ai_provider": "anthropic", "$ai_model": "claude-sonnet-4-5", "$ai_input_tokens": 100, "$ai_output_tokens": 50,
        "$ai_cache_read_input_tokens": 200, "$ai_cache_creation_input_tokens": 300, "$ai_total_cost_usd": 0.002235,
        **(properties or {}),
    }, **more)


def embedding(trace):
    one("$ai_embedding", trace, {
        "$ai_provider": "openai", "$ai_model": "text-embedding-3-small", "$ai_input_tokens": 1000,
        "$ai_total_cost_usd": 0.00002,
    }, silent=True)


def error(trace):
    one("$ai_generation", trace, {"$ai_is_error": True}, error=True, silent=True)


def trace(trace):
    one("$ai_trace", trace, {}, silent=True)


def attempt(work):
    try:
        work()
    except Exception:
        return
    raise RuntimeError("the call to a missing model worked")
