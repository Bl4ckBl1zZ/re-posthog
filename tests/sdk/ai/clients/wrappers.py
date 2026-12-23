"""Calls the AI wrappers of posthog-python like an application does, and says what each
call must have left behind. Argument: settings as JSON."""

import asyncio
import json
import sys

from cases import IMAGE, LARGE, attempt, say
import cases as expect
from langchain_anthropic import ChatAnthropic
from langchain_core.prompts import ChatPromptTemplate
from langchain_core.tools import tool
from langchain_openai import ChatOpenAI
from posthog import Posthog
from posthog.ai.anthropic import Anthropic
from posthog.ai.langchain import CallbackHandler
from posthog.ai.openai import AsyncOpenAI, OpenAI

settings = json.loads(sys.argv[1])
posthog = Posthog(settings["token"], host=settings["host"], flush_interval=0.5)
MODEL = "gpt-4o-mini"
PARAMETERS = {"type": "object", "properties": {"place": {"type": "string"}}, "required": ["place"]}


def about(trace):
    return {
        "posthog_distinct_id": "ai-user", "posthog_trace_id": trace, "posthog_groups": {"company": "acme"},
        "posthog_properties": {"case": trace, "$ai_session_id": "s-python"},
    }


def user(content):
    return [{"role": "system", "content": "Be brief"}, {"role": "user", "content": content}]


def read(stream):
    for _ in stream:
        pass


# OpenAI
options = {"api_key": "none", "base_url": f"{settings['models']}/v1", "posthog_client": posthog, "max_retries": 0}
openai = OpenAI(**options)


def chat(trace, **more):
    return openai.chat.completions.create(**{"model": MODEL, "messages": user("Hello"), **about(trace), **more})


chat("chat", temperature=0.5, max_tokens=100)
expect.openai("chat", {"$ai_model_parameters": {"temperature": 0.5, "max_tokens": 100}})
read(chat("chat-stream", stream=True))
expect.openai("chat-stream", {"$ai_stream": True})
tools = [{"type": "function", "function": {"name": "weather", "description": "The weather", "parameters": PARAMETERS}}]
chat("chat-tools", tools=tools)
expect.openai("chat-tools", tool=True)
read(chat("chat-tools-stream", tools=tools, stream=True))
expect.openai("chat-tools-stream", {"$ai_stream": True}, tool=True)
chat("chat-image", messages=user([
    {"type": "text", "text": "What is this?"}, {"type": "image_url", "image_url": {"url": IMAGE}},
]))
expect.openai("chat-image", image=True)
chat("chat-large", messages=user(LARGE))
expect.openai("chat-large", large=True)
chat("chat-private", posthog_privacy_mode=True)
expect.openai("chat-private", {"$ai_input": None, "$ai_output_choices": None}, silent=True)
attempt(lambda: chat("chat-error", model="missing"))
expect.error("chat-error")
openai.responses.create(model=MODEL, input="Hello", instructions="Be brief", **about("responses"))
expect.openai("responses")
read(openai.responses.create(model=MODEL, input="Hello", stream=True, **about("responses-stream")))
expect.openai("responses-stream", {"$ai_stream": True})
openai.embeddings.create(model="text-embedding-3-small", input="Hello", **about("embedding"))
expect.embedding("embedding")


async def together():
    client = AsyncOpenAI(**options)
    stream = await client.chat.completions.create(model=MODEL, messages=user("Hello"), stream=True, **about("chat-async"))
    async for _ in stream:
        pass


asyncio.run(together())
expect.openai("chat-async", {"$ai_stream": True})

# Anthropic
anthropic = Anthropic(api_key="none", base_url=settings["models"], posthog_client=posthog, max_retries=0)
CLAUDE = "claude-sonnet-4-5"


def message(trace, **more):
    return anthropic.messages.create(**{
        "model": CLAUDE, "max_tokens": 100, "system": "Be brief", "messages": [{"role": "user", "content": "Hello"}],
        **about(trace), **more,
    })


claude_tools = [{"name": "weather", "description": "The weather", "input_schema": PARAMETERS}]
message("claude")
expect.anthropic("claude")
read(message("claude-stream", stream=True))
expect.anthropic("claude-stream", {"$ai_stream": True})
message("claude-tools", tools=claude_tools)
expect.anthropic("claude-tools", tool=True)
read(message("claude-tools-stream", tools=claude_tools, stream=True))
expect.anthropic("claude-tools-stream", {"$ai_stream": True}, tool=True)
source = {"type": "base64", "media_type": "image/png", "data": IMAGE.split(",")[1]}
message("claude-image", messages=[
    {"role": "user", "content": [{"type": "image", "source": source}, {"type": "text", "text": "What is this?"}]},
])
expect.anthropic("claude-image", image=True)
attempt(lambda: message("claude-error", model="missing"))
expect.error("claude-error")


# LangChain
def config(trace):
    handler = CallbackHandler(
        client=posthog, distinct_id="ai-user", trace_id=trace, groups={"company": "acme"},
        properties={"case": trace, "$ai_session_id": "s-python"},
    )
    return {"callbacks": [handler]}


def langchain(**more):
    return ChatOpenAI(**{"api_key": "none", "base_url": f"{settings['models']}/v1", "model": MODEL, "max_retries": 0, **more})


@tool
def weather(place: str) -> str:
    """The weather"""
    return "Rain"


prompt = ChatPromptTemplate.from_messages([("system", "Be brief"), ("user", "{question}")])
(prompt | langchain()).invoke({"question": "Hello"}, config=config("langchain"))
expect.openai("langchain")
expect.trace("langchain")
read((prompt | langchain(stream_usage=True)).stream({"question": "Hello"}, config=config("langchain-stream")))
expect.openai("langchain-stream")
expect.trace("langchain-stream")
langchain().bind_tools([weather]).invoke("Hello", config=config("langchain-tools"))
expect.openai("langchain-tools", tool=True)
weather.invoke({"place": "Berlin"}, config=config("langchain-tool-run"))
claude = ChatAnthropic(api_key="none", base_url=settings["models"], model=CLAUDE, max_retries=0)
(prompt | claude).invoke({"question": "Hello"}, config=config("langchain-claude"))
# LangChain counts what the cache holds in the input tokens, and the handler takes it off again.
expect.anthropic("langchain-claude")
attempt(lambda: (prompt | langchain(model="missing")).invoke({"question": "Hello"}, config=config("langchain-error")))
expect.error("langchain-error")

posthog.shutdown()
say(done=True)
