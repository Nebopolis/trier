"""One review run through the Agent SDK."""

import asyncio
import dataclasses
import json
import shutil
import time
from collections import deque
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, Protocol

from claude_agent_sdk import (
    AgentDefinition,
    AssistantMessage,
    ClaudeAgentOptions,
    ClaudeSDKError,
    HookMatcher,
    RateLimitEvent,
    RateLimitInfo,
    ResultMessage,
    SystemMessage,
    ToolUseBlock,
    query,
)
from pydantic import BaseModel, ValidationError

from .findings import Finding, Review, Site, output_schema

if TYPE_CHECKING:
    from .store import Slot

PLUGIN_PARTS = (".claude-plugin", "skills")
STDERR_LINES = 20
CONTEXT_TOOLS = ("Read", "Glob", "Grep", "Bash(git diff:*)", "Bash(git log:*)", "Bash(git show:*)")

REVIEW_BLOCK = """Review it with the trier skill.

Scope: {scope}
{shell}

The folder {inputs} holds these files:
{files}

Return the review in the schema you were given."""

SHELL_NOTE = """
The shell runs only commands that start with {prefixes}. You are already in the checkout, so run each one on its own as written. A command with `cd`, `&&`, a pipe or an environment variable in front is refused.
"""

PRIOR_NOTE = """- prior.json is your review of the previous round. Reuse its keys for the same problems, set status to open for those still present, and list the keys that are gone under resolved."""

CONTEXT_NOTE = """- context.json is a starting set of connections found by another reader. It is not complete, and nothing in it is a finding until you have read the code."""

CONTEXT_PROMPT = """Map what the change touches. Report facts only, with no judgments about quality.

Scope: {scope}
{shell}
For each changed symbol, list its callers, the owners of the values it reads or writes, the tests that exercise it, the docs, config and CI that name it, and code elsewhere that looks like the same concept. Give each connection a site."""


def _when(epoch: int) -> str:
    moment = datetime.fromtimestamp(epoch, UTC)
    return f"{moment.astimezone():%Y-%m-%d %H:%M %Z} ({moment:%H:%M} UTC)"


class ReviewError(Exception):
    """Base of the failures a review run ends with."""


class AuthNotAllowed(ReviewError):
    """The run would use a credential the policy does not allow."""


class RateLimited(ReviewError):
    """The subscription's limit is hit until `resets_at`, a Unix time."""

    def __init__(self, resets_at: int | None):
        super().__init__("rate limited, and no reset time is known" if resets_at is None else f"rate limited until {_when(resets_at)}")
        self.resets_at = resets_at


class WouldSpendCredits(ReviewError):
    """The run would draw on paid overage credits."""


class NoReview(ReviewError):
    """The query ended without a review."""

    def __init__(self, message: str):
        super().__init__(message)
        self.message = message


class Policy(Protocol):
    """What a caller allows: which credentials to use and what to do at a rate limit."""

    def check_auth(self, source: str) -> None:
        """Raise AuthNotAllowed when the credential source is not allowed."""

    def on_rate_limit(self, info: RateLimitInfo) -> None:
        """Raise RateLimited or WouldSpendCredits when the limit stops the run."""


@dataclass(frozen=True)
class Planner:
    """What the planner is told of a variant it may name: its cost, and what it measured on the replays (mean recall on the dense cases, mean action items on the clean ones, or None when never run, over `cases` cases)."""

    cost_usd: float
    recall: float | None
    clean_items: float | None
    cases: int
    note: str


@dataclass(frozen=True)
class Variant:
    """One way to run the review: its models, effort and the repository whose plugin it uses, and what its review pass adds: other plugins' skills, tools, a note before the ask, and turn and time bounds in place of the case's."""

    name: str
    model: str
    effort: str | None
    context_model: str | None
    plugin: Path
    plugins: tuple[Path, ...] = dataclasses.field(default=(), kw_only=True)
    tools: tuple[str, ...] = dataclasses.field(default=(), kw_only=True)
    note: str = dataclasses.field(default="", kw_only=True)
    max_turns: int | None = dataclasses.field(default=None, kw_only=True)
    timeout_s: int | None = dataclasses.field(default=None, kw_only=True)
    agents: dict[str, AgentDefinition] = dataclasses.field(default_factory=dict, kw_only=True)
    planner: Planner | None = dataclasses.field(default=None, kw_only=True)


@dataclass(frozen=True)
class Request:
    """One review to run: where, what to ask, and what bounds the run."""

    checkout: Path
    base: str | None
    ask: str
    prior: Review | None
    allowed_tools: tuple[str, ...]
    max_turns: int
    timeout_s: int
    slot: "Slot | None" = None
    prior_head: str | None = None
    prior_failures: "Failures | None" = None


@dataclass(frozen=True)
class Usage:
    """What one pass cost."""

    model: str
    cost_usd: float
    turns: int
    seconds: float
    auth_source: str


@dataclass(frozen=True)
class Failures:
    """What a run went on without: the find passes that gave no answer, and the candidates no vote or ruling settled."""

    passes: tuple[str, ...] = ()
    unruled: int = 0

    def __bool__(self) -> bool:
        return bool(self.passes or self.unruled)

    def describe(self) -> str:
        """What the run went on without, in one clause."""
        said = []
        if self.passes:
            said.append(f"{len(self.passes)} find pass(es) gave no answer ({', '.join(self.passes)})")
        if self.unruled:
            said.append(f"{self.unruled} candidate(s) went unruled and are kept as found")
        return " and ".join(said)


@dataclass(frozen=True)
class PlanRecord:
    """What a planner chose: the variant it named, or the passes it answered, in a variant's YAML shape, whether they run at once, its reason, and what they were estimated to cost, or None when they did not parse. `fallback` says why the variant's fallback passes ran in their place, or is None when the plan ran."""

    passes: list[dict[str, Any]]
    parallel: bool
    reason: str
    estimate_usd: float | None
    fallback: str | None
    variant: str | None = None


@dataclass(frozen=True)
class Run:
    """A review and what each pass cost: the context pass if any, then the review. `candidates` is the pool the verify pass received, or None for a variant with no find passes. `failures` says what the review is partial by. `plan` is the planner's record, or None for a variant with no planner."""

    review: Review
    usage: list[Usage]
    candidates: list[Finding] | None = None
    failures: Failures = Failures()
    plan: PlanRecord | None = None


class Connection(BaseModel):
    """One fact that ties a changed symbol to other code."""

    changed: str
    relation: Literal["caller", "owner", "test", "doc", "config", "ci", "similar"]
    site: Site
    note: str


class ContextMap(BaseModel):
    """The connections the context pass found."""

    connections: list[Connection]


def materialize_plugin(source: Path, into: Path) -> Path:
    """Copy the plugin's manifest and skills, and nothing else, into `into`."""
    into.mkdir(parents=True)
    for part in PLUGIN_PARTS:
        shutil.copytree(source / part, into / part)
    return into


def materialize_extra(variant: Variant, work: Path) -> list[Path]:
    """Copy each of the variant's extra plugins under `work`."""
    return [materialize_plugin(p, work / f"plugin-{n}") for n, p in enumerate(variant.plugins, 1)]


async def ask[T: BaseModel](
    prompt: str, options: ClaudeAgentOptions, model: type[T], policy: Policy, timeout_s: int,
    transcript: Path | None = None, label: str = "", query_fn=query,
) -> tuple[T, Usage]:
    """Run one query, enforce the policy on it, and parse its structured answer."""
    start = time.monotonic()
    auth_source = ""
    result: ResultMessage | None = None
    stderr: deque[str] = deque(maxlen=STDERR_LINES)
    options = dataclasses.replace(options, stderr=stderr.append)
    try:
        async with asyncio.timeout(timeout_s):
            async for message in query_fn(prompt=prompt, options=options):
                if isinstance(message, SystemMessage) and message.subtype == "init":
                    auth_source = message.data["apiKeySource"]
                    policy.check_auth(auth_source)
                elif isinstance(message, RateLimitEvent):
                    policy.on_rate_limit(message.rate_limit_info)
                elif isinstance(message, AssistantMessage) and transcript is not None:
                    for block in message.content:
                        if isinstance(block, ToolUseBlock):
                            with transcript.open("a") as out:
                                line = {"pass": label, "tool": block.name, "input": block.input, "id": block.id, "parent": message.parent_tool_use_id}
                                out.write(json.dumps(line) + "\n")
                elif isinstance(message, ResultMessage):
                    result = message
    except TimeoutError:
        raise NoReview(f"no answer within {timeout_s} seconds") from None
    except ClaudeSDKError as error:
        raise NoReview(f"{error}\n" + "\n".join(stderr)) from None
    if result is None or result.is_error or not result.structured_output:
        raise NoReview(f"no answer: {result.result if result else 'the query gave no result'}")
    try:
        answer = model.model_validate(result.structured_output)
    except ValidationError as error:
        raise NoReview(f"the answer does not fit the schema: {error}") from None
    usage = Usage(options.model or "", result.total_cost_usd or 0.0, result.num_turns, time.monotonic() - start, auth_source)
    return answer, usage


def _scope(request: Request) -> str:
    if request.base is None:
        return "the whole checkout"
    return f"the change from {request.base} to HEAD (`git diff {request.base}...HEAD`)"


def _shell(tools: tuple[str, ...]) -> str:
    prefixes = [t.removeprefix("Bash(").removesuffix(":*)") for t in tools if t.startswith("Bash(") and t.endswith(":*)")]
    if not prefixes or "Bash" in tools:
        return ""
    return SHELL_NOTE.format(prefixes=", ".join(f"`{p}`" for p in prefixes))


def subagent_capture(artifacts: Path, transcript: Path, label: str) -> dict[str, list[HookMatcher]]:
    """A SubagentStop hook that saves each subagent's transcript under `artifacts` and notes its end in `transcript`."""

    async def on_stop(input_data, tool_use_id, context):
        folder = artifacts / "subagents"
        folder.mkdir(parents=True, exist_ok=True)
        agent_id = input_data["agent_id"]
        shutil.copyfile(input_data["agent_transcript_path"], folder / f"{agent_id}.jsonl")
        line = {"pass": label, "subagent": agent_id, "type": input_data["agent_type"], "last": input_data.get("last_assistant_message")}
        with transcript.open("a") as out:
            out.write(json.dumps(line) + "\n")
        return {}

    return {"SubagentStop": [HookMatcher(hooks=[on_stop])]}


def _options(
    request: Request, variant: Variant, plugins: list[Path], model: str, tools: tuple[str, ...], schema: dict, inputs: Path,
    max_turns: int, agents: dict[str, AgentDefinition] | None = None, hooks: dict[str, list[HookMatcher]] | None = None,
) -> ClaudeAgentOptions:
    return ClaudeAgentOptions(
        agents=agents,
        forward_subagent_text=False,
        hooks=hooks,
        model=model,
        effort=variant.effort if model == variant.model else None,
        plugins=[{"type": "local", "path": str(p)} for p in plugins],
        setting_sources=[],
        allowed_tools=list(tools),
        permission_mode="dontAsk",
        output_format={"type": "json_schema", "schema": schema},
        add_dirs=[inputs],
        cwd=request.checkout,
        max_turns=max_turns,
    )


async def review(request: Request, variant: Variant, policy: Policy, work: Path, transcript: Path) -> Run:
    """Run the review, after a context pass when the variant has one."""
    plugin = [materialize_plugin(variant.plugin, work / "plugin")]
    extra = materialize_extra(variant, work)
    inputs = work / "inputs"
    inputs.mkdir(parents=True, exist_ok=True)
    scope = _scope(request)
    usage: list[Usage] = []
    files = []
    if variant.context_model:
        options = _options(request, variant, plugin, variant.context_model, CONTEXT_TOOLS, ContextMap.model_json_schema(), inputs, request.max_turns)
        context, used = await ask(
            CONTEXT_PROMPT.format(scope=scope, shell=_shell(CONTEXT_TOOLS)), options, ContextMap, policy, request.timeout_s, transcript, "context"
        )
        (inputs / "context.json").write_text(context.model_dump_json(indent=2))
        usage.append(used)
        files.append(CONTEXT_NOTE)
    if request.prior is not None:
        (inputs / "prior.json").write_text(request.prior.model_dump_json(indent=2))
        files.append(PRIOR_NOTE)
    tools = request.allowed_tools + variant.tools
    block = REVIEW_BLOCK.format(scope=scope, shell=_shell(tools), inputs=inputs, files="\n".join(files) or "- none")
    note = variant.note.format(inputs=inputs) + "\n\n" if variant.note else ""
    prompt = request.ask + "\n\n" + note + block
    max_turns, timeout_s = variant.max_turns or request.max_turns, variant.timeout_s or request.timeout_s
    agents = variant.agents or None
    hooks = subagent_capture(work / "artifacts", transcript, "review") if agents else None
    options = _options(request, variant, plugin + extra, variant.model, tools, output_schema(), inputs, max_turns, agents, hooks)
    answer, used = await ask(prompt, options, Review, policy, timeout_s, transcript, "review")
    usage.append(used)
    return Run(answer, usage)
