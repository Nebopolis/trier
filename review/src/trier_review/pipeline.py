"""A review in passes: map what the change touches, then find candidate problems hunk by hunk (or load them from a stored run) and verify, judge, winnow or pool them."""

import asyncio
import dataclasses
import json
import shutil
import subprocess
from collections.abc import AsyncIterator, Collection, Coroutine
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Literal, get_args

import yaml
from claude_agent_sdk import ClaudeAgentOptions, ClaudeSDKClient, HookMatcher, ResultMessage, query
from pydantic import BaseModel, Field

from . import agent, cases, findings
from .agent import ContextMap, Failures, NoReview, PlanRecord, Policy, Request, Run, Usage, Variant
from .diff import git_diff, touches_code, touches_docs, tree_diff
from .findings import (
    ActionItem, AlreadyThere, Basis, Finding, Kind, KnownLimit, Lines, Review, Size, Span, pooled,
)
from .store import Slot, Store
from .tools import SERVER, TOOL_NAMES, Hunk, HunkQueue, Order, hunks, server

BLIND_TOOLS = ("Read", "Grep", "Glob")
MAX_FOLLOW_UPS = 2

FIND_PROMPT = """List every candidate problem in {scope}. Recall matters here, since a later pass checks each one. Do not stop after a few, and include a candidate when you are unsure. A candidate still needs file and line evidence. An empty list is right only when nothing in scope is wrong. You are one finder of a fan-out of finders: review as a single reader, and launch no subagents of your own.
{shell}{hunks}{focus}
The folder {inputs} holds these files:
{files}

Return the candidates in the schema you were given."""

HUNK_NOTE = """
The changed code comes as hunks. Call next_hunk until none are left. For each hunk, read the code around it before you record it: the function or block it sits in, and the callers of anything it changes. Then call record_hunk before you take the next one. The review is not accepted until every hunk handed out is recorded.
"""

FOCUS_NOTE = "\nFocus: {paragraph} Report only problems of that kind.\n"

REFERENCES = Path("skills/trier/references")


def load_focuses(plugin: Path) -> dict[str, str]:
    """The focus texts of the plugin's finders.md: each `## <name>` section's body, by name."""
    path = plugin / REFERENCES / "finders.md"
    if not path.is_file():
        raise ValueError(f"the finders are read from {path}, which is missing")
    focuses: dict[str, str] = {}
    name: str | None = None
    for line in path.read_text().splitlines():
        if line.startswith("## "):
            name = line[3:].strip()
            if name in focuses:
                raise ValueError(f"{path} has two sections named {name}")
            focuses[name] = ""
        elif name is not None:
            focuses[name] += line + "\n"
    empty = [n for n, text in focuses.items() if not text.strip()]
    if empty:
        raise ValueError(f"{path} has no text under {', '.join(empty)}")
    return {n: text.strip() for n, text in focuses.items()}


def load_filter(plugin: Path) -> str:
    """The plugin's filter.md: how to rule on a candidate as the owner would."""
    path = plugin / REFERENCES / "filter.md"
    if not path.is_file():
        raise ValueError(f"the filter's guidance is read from {path}, which is missing")
    return path.read_text().strip()


def load_strategy(code: Path) -> str:
    """The code tree's review/STRATEGY.md: what each review strategy cost and found."""
    path = code / "review" / "STRATEGY.md"
    if not path.is_file():
        raise ValueError(f"the planner reads {path}, which is missing")
    return path.read_text().strip()


SEED_NOTE = "- candidates.json lists the candidates found so far. Find what they missed. Do not repeat them."

VERIFY_PROMPT = """Verify the candidates for {scope}.
{shell}
The folder {inputs} holds these files:
{files}

The candidates came from earlier passes that were told to over-report. For each one, read the code it cites and decide whether it is real. Keep it only when a normal run hits it or it breaks a design rule in a way that matters. Set its kind and section. Merge duplicates into one finding with all their sites. Add no finding that is not a candidate. An empty review is the correct answer for a change with no real problems. Rank the findings as the trier skill says.

Return the review in the schema you were given."""

JUDGE_PROMPT = """{ask}

Rule on one candidate problem that an earlier pass raised about {scope}. Read the code it cites, and the code around it, before you answer. Answer each question on its own: does the claim hold at HEAD; is the problem already there at the base; does a normal run of the code meet it; which rule of the trier skill does it break, if any, quoted; is it true but trivia, not worth naming even as a known limit. Give the reason in one or two sentences with file and line.
{shell}
The candidate:
{candidate}

Return the ruling in the schema you were given."""

MERGE_PROMPT = """{ask}

{inputs}/kept.json holds the findings that survived a ruling on each one, each with its section already decided. Write the review of {scope} from them: merge findings that describe the same problem into one finding with all their sites, rank them as the trier skill says, and fill the review's other fields. Do not add a finding, drop one, or change a section.
{shell}{files}
Return the review in the schema you were given."""

BAR_PROMPT = """{ask}

Rule on one candidate problem that an earlier pass raised about {scope}. Read the code it cites and the code around it first. Answer each question on its own, from the code, the pull request and its commit messages ({log}):
- holds: is the claim true of the code at HEAD, as stated? A claim that is wrong as stated is false, even when a weaker true point hides inside it.
- kind: defect when the code does the wrong thing when it runs; rule when the code works but its design, duplication or tests break a trier rule; doc when a doc, comment or help text disagrees with the code.
- stated_caveat: does the pull request's description, a commit message, a comment or a doc in the change already state this behavior as a known caveat? A choice that breaks a trier rule is not a caveat, even when the pull request names it.
- hit_in_use: for a defect, does a normal run, or a failure the code is built to handle (a retry, a restart, an error path), meet the problem? Answer no when it needs a crash or kill at an exact moment, input this repository does not produce, or a caller that does not exist. For a rule or a doc, answer true.
- loud_and_quick_to_fix: for a defect, when it goes wrong, does it fail loudly at once (a crash, an error, a failed check) in a way that is quick to fix? Answer no when it goes wrong silently, gives a wrong answer, loses or cancels work, or misleads a reader. For a rule or a doc, answer false.
- rule: which rule of the trier skill does it break, quoted from the skill's rules, or none?
Give the reason in one or two sentences with file and line.
{shell}
The candidate:
{candidate}

Return the ruling in the schema you were given."""

EXAMPLES_PROMPT = """{ask}

Rule on {subject} that an earlier pass raised about {scope}, as the repository's owner would. The guidance comes first, then the owner's rulings it speaks of.

{guidance}

The owner's rulings:

{examples}

The pull request's commit messages: {log}.
{shell}
{heading}
{candidate}

{answer}"""

ONE_CANDIDATE = {
    "subject": "one candidate problem", "heading": "The candidate:", "answer": "Return the ruling in the schema you were given.",
}
BATCH_OF_CANDIDATES = {
    "subject": "each of the candidate problems below", "heading": "The candidates:",
    "answer": "Return one ruling for each candidate, with the candidate's id in the ruling's id, in the schema you were given.",
}

GATE_PROMPT = """{ask}

{inputs}/kept.json holds the findings that survived a ruling on each one about {scope}. Decide, for each, whether the owner would hold this pull request's merge until it is fixed. Most changes need nothing, and an empty answer is the correct one for a change that needs nothing. Return the keys of the findings to keep; you may drop findings but not add or change them.
{shell}
Return the keys in the schema you were given."""

Split =Literal["whole", "file"]
Visibility = Literal["full", "mapped"]
Seed = Literal["none", "previous"]
ToolName = Literal["hunks", "references", "complexity"]
When = Literal["always", "code", "docs"]
Ask = Literal["bar", "examples"]
Verdict = Literal["action_item", "already_there", "known_limit", "not_real"]
SEVERITY: tuple[Verdict, ...] = ("not_real", "known_limit", "already_there", "action_item")


@dataclass(frozen=True)
class MapPass:
    """Lists what the change touches."""

    model: str
    effort: str | None


@dataclass(frozen=True)
class FindPass:
    """Lists candidate problems, over the whole change or one file at a time, and makes no call when its `when` does not hold of the diff."""

    model: str
    effort: str | None
    split: Split
    order: Order
    visibility: Visibility
    seed: Seed
    tools: tuple[ToolName, ...]
    chunk: int | None = None
    focus: str | None = None
    when: When = "always"


@dataclass(frozen=True)
class VerifyPass:
    """Decides which candidates are real and writes the review."""

    model: str
    effort: str | None


@dataclass(frozen=True)
class JudgePass:
    """Rules on each candidate in its own call, up to `jobs` at once, then merges the ones that stand, and those whose ruling failed, into the review."""

    model: str
    effort: str | None
    jobs: int = 4


@dataclass(frozen=True)
class PoolPass:
    """Ends the run with every candidate in the pool as the review, with no call."""


@dataclass(frozen=True)
class StoredPass:
    """Fills the pool with the stored candidates of the same case, repeat and round from `variant` in `batch`, with no call, or only those whose key is in `keys` when it is given."""

    batch: str
    variant: str
    keys: frozenset[str] | None = None


@dataclass(frozen=True)
class WinnowPass:
    """Rules on each candidate with `votes` calls, up to `jobs` at once, keeps those a majority upholds and those whose every vote failed, and has the `gate` model, if any, drop more before the merge.

    With `ask` examples each vote reads the owner's labeled rulings on the other replay cases and gives a verdict.
    With `batch` above 1 a vote is one call per `batch` candidates, which returns a ruling for each by the id the batch gave it; a candidate it leaves out, or gives twice, has no ruling from that vote.
    """

    model: str
    effort: str | None
    votes: int = 3
    gate: str | None = None
    jobs: int = 4
    ask: Ask = "bar"
    batch: int = 1


@dataclass(frozen=True)
class SinglePass:
    """Reviews the change as one reader with the trier skill, and re-reviews it over the prior review when the request has one."""

    model: str
    effort: str | None


@dataclass(frozen=True)
class PlanPass:
    """Has `model` choose the passes of the review from the menu, by reading the whole change, in place of the rest of the variant. The variant's `fallback` runs when the plan fails or is refused, or would cost more than `ceiling_usd`."""

    model: str
    effort: str | None
    ceiling_usd: float


Pass = MapPass | FindPass | StoredPass | VerifyPass | JudgePass | PoolPass | WinnowPass | SinglePass | PlanPass

# What each pass the planner may use typically costs, in dollars per pull request, as STRATEGY.md measured them.
COSTS: dict[type, float] = {FindPass: 1.2, JudgePass: 4.0, VerifyPass: 0.7, PoolPass: 0.0, WinnowPass: 8.0, SinglePass: 0.6}
OPUS = "claude-opus-5-5"
SONNET = "claude-sonnet-5-5"
DIFF_BUDGET = 150_000

MENU = f"""You choose the `passes` of the review from these building blocks, in the shape of a variant's `passes` in variants.yaml: one entry per pass, with `kind` and the fields named here. Anything else, or a pass that is not allowed, makes the harness run the standard passes instead. Costs are typical dollars per pull request, as STRATEGY.md measured them.

- single (about ${COSTS[SinglePass]:.2f}): one Opus reader reviews the whole change as the trier skill says, and ends the review. Fields: kind, model {OPUS}, effort (optional). With a prior review it re-reviews over it, keeping its keys. It takes no other pass. One run finds about a third of the problems on a dense change, and about three quarters of what it raises is real.
- find (about ${COSTS[FindPass]:.2f} each): one Opus finder lists candidate problems, and a later pass rules on them. Fields: kind, model {OPUS}, effort (optional), focus (optional: a section name of the finders' focuses above), tools (hunks, references, complexity: the general finder uses all three, a focused finder uses references), when (optional: code or docs, to skip the finder when the diff has none). The focuses correctness, ownership, state, edges, absence, requirements, producers and touched are measured. The focuses failures, tests and docs are unmeasured. Set `parallel` true to run the find passes at once; it needs at least two. A find pass you compose must be Opus: Sonnet and Haiku finders add little next to Opus. The variants below that use them are cheap and find little.
- judge (about ${COSTS[JudgePass]:.2f}): rules on each candidate in its own call and writes the review from the ones that stand; it ends the review. Fields: kind, model {OPUS}, effort (optional). Per-candidate judging has the best single-finder recall, and it pads a clean change.
- verify (about ${COSTS[VerifyPass]:.2f}): one Opus call checks every candidate together and writes the review; it ends the review. Fields: kind, model {OPUS}, effort (optional). One general finder then verify found about half of the owed problems on the dense replays, at about $1.90 in all.
- pool: ends the review with every candidate as found, with no call. Fields: kind. Pooled finders give the full recall and a long list of items: 5 to 24 action items on a change that needs nothing.
- winnow (about ${COSTS[WinnowPass]:.2f} for a full pool, about $0.20 per candidate): rules on each candidate as the owner would, from the owner's rulings, and writes the review; it ends the review. Fields: kind, model {SONNET}, ask examples, votes 1, batch (optional, a number: candidates per call), jobs (optional). It keeps the pool's recall and raises about a fifth of its items, 0 to 2 on a change that needs nothing. Only the examples winnow with one vote is allowed.

What each finder found alone on the replays, as a share of the owed problems before any filter: general 0.50 (about $1.60), requirements 0.40, touched 0.32, absence 0.25, producers 0.24 (about $0.50 to $0.70 each). Finders overlap: general with the winnow found 0.46 for about $3.75 with nothing raised on the clean changes; general, requirements and producers with the winnow found 0.60 for about $7.60; all five with the winnow found 0.63 to 0.69 for about $8 to $20.

Exactly one of single, judge, verify, pool or winnow ends the list, and a list with a find pass needs one of judge, verify, pool or winnow. The full pooled review is five Opus finders at once, one general and one each focused requirements, producers, touched and absence, then the examples winnow with one Sonnet vote. It costs $10 to $20 on most pull requests and finds the most; spend it when the change needs it. Anything smaller trades some recall for cost, so choose it only when the change is small, light or plain enough that the findings would be the same."""

VARIANTS_HEAD = """Instead of passes you may name one of these variants in `variant`, with `passes` empty. The harness runs it as it is. Each line gives the typical cost per pull request and what the variant measured on the replay cases: recall is the mean share of the owed problems it found on the dense cases, and clean items is the mean number of action items it raised on the two clean changes, where 0 is right. A number that is not given was never measured."""


def variant_menu(named: dict[str, Variant]) -> str:
    """The variants the planner may name, one line each from the variant's planner block, cheapest first."""
    lines = []
    for name, v in sorted(named.items(), key=lambda n: (n[1].planner.cost_usd if n[1].planner else 0, n[0])):
        if v.planner is None:
            continue
        p = v.planner
        recall = "Recall not measured" if p.recall is None else f"Recall {p.recall:.2f}"
        clean = "clean items not measured" if p.clean_items is None else f"clean items {p.clean_items:g}"
        measured = f"{recall}, {clean}, over {p.cases} cases." if p.cases else "Unmeasured."
        lines.append(f"- {name} (about ${p.cost_usd:.2f}): {p.note}. {measured}")
    return VARIANTS_HEAD + "\n\n" + "\n".join(lines)


def load_named(code: Path) -> dict[str, Variant]:
    """The variants of the code tree's review/variants.yaml, by name."""
    # Imported here since batches imports this module.
    from .batches import load_variants

    path = code / "review" / "variants.yaml"
    if not path.is_file():
        raise ValueError(f"the planner reads the variants from {path}, which is missing")
    return {v.name: v for v in load_variants(yaml.safe_load(path.read_text()), code)}


PLAN_PROMPT = """{ask}

You plan the review of {scope}. You do not review it: choose the passes that do, and the harness runs them. The goal is right-sized cost, not a better review than the full pooled review. Match the findings the full pooled review would give at the lowest cost this change allows, and spend the full pooled review when the change needs it. A small or light change needs far less than a large, dense or critical one, and only reading the whole change tells you which this is, so read it, and read any code around it that you need. The plan's estimated cost must stay under ${ceiling:.2f}, or the harness runs the standard passes instead.
{shell}
The change:

{diff}
{prior}
What the review strategies measured, from STRATEGY.md:

{strategy}

The finders' focuses, from finders.md:

{finders}

How a candidate is ruled on, from filter.md:

{filter}

The menu:

{menu}

Return either the name of one listed variant or the passes, never both, with whether the find passes run at once and your reason in one paragraph, in the schema you were given."""

PRIOR_PLAN_NOTE = """
This is a re-review. Your review of the previous round, then what changed since the head it reviewed ({since}):

{prior}
{partial}
{changes}
"""

PRIOR_PARTIAL_NOTE = "\nThat review was partial, so do not treat it as complete: {what}.\n"
PRIOR_DIFF_NOTE = "The diff below compares the previous head's tree with HEAD directly. After a rebase it can include changes that came in from the upstream branch."
PRIOR_GONE_NOTE = (
    "The previous head is gone from this checkout's history, which happens when the branch was rebased or force-pushed. "
    "Judge from the review above and the whole change."
)


@dataclass(frozen=True)
class PipelineVariant(Variant):
    """A variant that runs its passes in place of one review query, with its find passes at once when `parallel`. A variant whose only pass is a plan pass runs `fallback`, with its find passes at once when `parallel`, when the plan fails."""

    passes: tuple[Pass, ...]
    parallel: bool = dataclasses.field(default=False, kw_only=True)
    fallback: tuple[Pass, ...] = dataclasses.field(default=(), kw_only=True)


class Candidates(BaseModel):
    """What a find pass returns: candidate problems, whose keys may repeat across passes."""

    findings: list[Finding]


class Ruling(BaseModel):
    """A judge's answers about one candidate."""

    holds: bool = Field(description="The claim is true of the code at HEAD, checked by reading it.")
    at_base: bool = Field(description="The problem is already there at the base, not added by the change.")
    normal_run_hits: bool = Field(description="A normal run of the code meets the problem.")
    rule: str | None = Field(description="The rule of the trier skill the problem breaks, quoted from the skill's rules, or null.")
    trivia: bool = Field(description="True but not worth naming, even as a known limit.")
    reason: str = Field(description="One or two sentences, with file and line.")

    def section(self) -> Literal["action_item", "already_there", "known_limit"] | None:
        """The section the candidate belongs in, or None when it is dropped."""
        if not self.holds or self.trivia:
            return None
        if self.at_base:
            return "already_there"
        return "action_item" if self.normal_run_hits or self.rule else "known_limit"


class Bar(BaseModel):
    """One vote on a candidate: the answers to the questions the owner's bar asks."""

    holds: bool = Field(description="The claim is true of the code at HEAD as stated, checked by reading it.")
    kind: Literal["defect", "rule", "doc"] = Field(description="A defect in what the code does, a trier rule its design, duplication or tests break, or a doc that disagrees with the code.")
    stated_caveat: bool = Field(description="The pull request, a commit message, a comment or a doc in the change states this behavior as a known caveat. A choice that breaks a trier rule is not one.")
    hit_in_use: bool = Field(description="For a defect, a normal run or a failure the code is built to handle meets it. True for a rule or a doc.")
    loud_and_quick_to_fix: bool = Field(description="For a defect, it fails loudly at once in a way that is quick to fix. False for a rule or a doc.")
    rule: str | None = Field(description="The trier rule it breaks, quoted, or null.")
    reason: str = Field(description="One or two sentences, with file and line.")

    def upholds(self) -> bool:
        """Whether this vote keeps the candidate: true and not a stated caveat, and then a defect use meets that does not fail loudly, a broken rule it names, or a wrong doc."""
        if not self.holds or self.stated_caveat:
            return False
        match self.kind:
            case "defect":
                return self.hit_in_use and not self.loud_and_quick_to_fix
            case "rule":
                return self.rule is not None
            case "doc":
                return True


class OwnerRuling(BaseModel):
    """One vote on a candidate, given as the owner would rule on it after reading the owner's labeled rulings."""

    holds: bool = Field(description="The claim is true of the code at HEAD as stated, checked by reading it.")
    verdict: Verdict = Field(description="action_item to fix in this pull request, already_there when worth fixing but the code before the change had it too, known_limit when true but not worth a fix, not_real when wrong, stated as a caveat or below the owner's bar.")
    like: str | None = Field(description="The key of the owner's ruling closest to this candidate, or null.")
    reason: str = Field(description="One or two sentences, with file and line, naming what in the owner's rulings decides it.")


class KeyedRuling(OwnerRuling):
    """The owner's ruling on one candidate of a batch, named by the id the batch gave the candidate."""

    id: int = Field(description="The id the batch gave the candidate this ruling is about.")


class BatchRulings(BaseModel):
    """What a batched vote returns: one ruling for each candidate it was given."""

    rulings: list[KeyedRuling]


class Keys(BaseModel):
    """What the gate returns: the keys of the findings to keep."""

    keep: list[str]


class PlannedPass(BaseModel):
    """One pass of a plan, with the fields of a variant's pass in variants.yaml."""

    kind: str
    model: str | None = None
    effort: str | None = None
    focus: str | None = None
    tools: list[str] | None = None
    when: str | None = None
    ask: str | None = None
    votes: int | None = None
    batch: int | None = None
    jobs: int | None = None


class Plan(BaseModel):
    """What the planner returns: the passes, whether the find passes run at once, and why."""

    passes: list[PlannedPass] = Field(description="The passes, or empty when a variant is named.")
    variant: str | None = Field(default=None, description="The name of one listed variant to run as it is, or null when passes are given. Never both.")
    parallel: bool
    reason: str = Field(description="One paragraph: what the change is, and why these passes or this variant are enough for it.")


def refusal(passes: tuple[Pass, ...]) -> str | None:
    """Why the planner may not run these passes, or None when each is a building block of the menu."""
    for p in passes:
        name = type(p).__name__.removesuffix("Pass").lower()
        match p:
            case FindPass() | JudgePass() | VerifyPass() | SinglePass() if p.model != OPUS:
                return f"a {name} pass on {p.model}, and only {OPUS} is allowed"
            case WinnowPass() if p.ask != "examples" or p.votes != 1 or p.model != SONNET:
                return f"a winnow pass with ask {p.ask}, {p.votes} votes and model {p.model}, and only ask examples with 1 vote on {SONNET} is allowed"
            case FindPass() | JudgePass() | VerifyPass() | SinglePass() | PoolPass() | WinnowPass():
                pass
            case _:
                return f"a {name} pass, which is not on the menu"
    return None


def estimate(passes: tuple[Pass, ...]) -> float:
    """What the passes typically cost, in dollars, from COSTS, for passes `refusal` accepted."""
    return sum(COSTS[type(p)] for p in passes)


def majority_upholds(votes: list[Bar]) -> bool:
    """Whether more than half of the votes keep the candidate."""
    return 2 * sum(v.upholds() for v in votes) > len(votes)


def decided(votes: list[OwnerRuling]) -> Verdict | None:
    """The section most of the votes that hold give, with a tie going to the less severe one, or None when the candidate is dropped."""
    holding = [v.verdict for v in votes if v.holds]
    if not holding:
        return None
    top = max(SEVERITY, key=lambda s: (holding.count(s), -SEVERITY.index(s)))
    return None if top == "not_real" else top


def owner_rulings(code: Path, leave_out: str | None) -> str:
    """The owner's rulings on every replay case of the code tree except the one named, one block each."""
    replays = [c for c in cases.load(code / "evals", code) if isinstance(c.source, cases.Replay)]
    if not replays:
        raise ValueError(f"an examples winnow needs replay cases, and {code / 'evals'} has none")
    blocks = [
        f"pull request: {c.source.pull.title}\nfiles: {', '.join(e.files)}\n"
        f"key: {e.key}\ntitle: {e.title}\nkind: {e.kind.value}\nsection: {e.section}\nreal: {str(e.real).lower()}\nnote: {e.note}"
        for c in replays if c.name != leave_out and isinstance(c.source, cases.Replay)
        for e in c.key
        if isinstance(e, cases.LedgerEntry)
    ]
    if not blocks:
        raise ValueError(f"an examples winnow needs rulings from replay cases other than {leave_out}, and there are none")
    return "\n\n".join(blocks)


def placed(candidate: Finding, section: str) -> Finding:
    """The candidate in `section`, keeping its kind, title, sites and text. Fields the new section needs that it lacks are empty."""
    if candidate.section == section:
        return candidate
    common = {f: getattr(candidate, f) for f in ("key", "title", "rule", "sites", "status")}
    kind = getattr(candidate, "kind", Kind.design)
    text = candidate.case if isinstance(candidate, KnownLimit) else candidate.scenario
    empty = Lines(added=Span(low=0, high=0), removed=Span(low=0, high=0))
    match section:
        case "action_item":
            return ActionItem(
                **common, section=section, kind=kind, scenario=text, basis=Basis.inferred, goal="", done_when="",
                proposed_shape="", size=Size(code=empty, tests=empty, docs=empty, sites="", anchor=None), depends_on=[],
            )
        case "already_there":
            return AlreadyThere(**common, section=section, kind=kind, scenario=text)
        case _:
            return KnownLimit(**common, section=section, case=text, cost="")


async def together[T](calls: list[Coroutine[Any, Any, T]], jobs: int | None = None) -> list[T]:
    """Run the calls at once, up to `jobs` at a time, and return their results in order. One failure cancels the rest and is raised as itself."""
    gate = asyncio.Semaphore(jobs or len(calls) or 1)

    async def limited(call: Coroutine[Any, Any, T]) -> T:
        async with gate:
            return await call

    tasks = [asyncio.ensure_future(limited(c)) for c in calls]
    try:
        return await asyncio.gather(*tasks)
    except BaseException:
        for task in tasks:
            task.cancel()
        raise


def _choice(name: str, what: str, value: Any, allowed: Any) -> Any:
    options = allowed if isinstance(allowed, tuple) else get_args(allowed)
    if value not in options:
        raise ValueError(f"variant {name}: {what} {value!r} is not one of {options}")
    return value


def _pass(name: str, raw: dict) -> Pass:
    match raw["kind"]:
        case "pool":
            return PoolPass()
        case "stored":
            return StoredPass(raw["batch"], raw["variant"], None if raw.get("keys") is None else frozenset(raw["keys"]))
    model, effort = raw["model"], raw.get("effort")
    match raw["kind"]:
        case "map":
            return MapPass(model, effort)
        case "verify":
            return VerifyPass(model, effort)
        case "judge":
            return JudgePass(model, effort, **({"jobs": raw["jobs"]} if "jobs" in raw else {}))
        case "winnow":
            given = {k: raw[k] for k in ("votes", "gate", "jobs", "batch") if k in raw}
            ask = _choice(name, "ask", raw.get("ask", "bar"), Ask)
            size = given.get("batch", 1)
            if type(size) is not int or size < 1 or (size > 1 and ask != "examples"):
                raise ValueError(f"variant {name}: batch must be a positive number, and above 1 only with ask examples")
            return WinnowPass(model, effort, **given, ask=ask)
        case "single":
            return SinglePass(model, effort)
        case "plan":
            ceiling = raw.get("ceiling_usd")
            if isinstance(ceiling, bool) or not isinstance(ceiling, (int, float)) or ceiling <= 0:
                raise ValueError(f"variant {name}: a plan pass needs a ceiling_usd above 0")
            return PlanPass(model, effort, float(ceiling))
        case "find":
            return FindPass(
                model, effort,
                _choice(name, "split", raw.get("split", "whole"), Split),
                _choice(name, "order", raw.get("order", "forward"), Order),
                _choice(name, "visibility", raw.get("visibility", "full"), Visibility),
                _choice(name, "seed", raw.get("seed", "none"), Seed),
                tuple(_choice(name, "tool", t, ToolName) for t in raw.get("tools", ())),
                raw.get("chunk"),
                raw.get("focus"),
                _choice(name, "when", raw.get("when", "always"), When),
            )
        case other:
            raise ValueError(f"variant {name}: pass kind {other!r} is not map, find, stored, verify, judge, pool, winnow, single or plan")


def parse_passes(name: str, raw: list[dict], parallel: bool = False, focuses: Collection[str] | None = None) -> tuple[Pass, ...]:
    """Read a variant's passes from its YAML, and check their order and, when `focuses` is given, each find pass's focus."""
    passes = tuple(_pass(name, r) for r in raw)
    if any(isinstance(p, PlanPass) for p in passes):
        if len(passes) != 1:
            raise ValueError(f"variant {name}: a plan pass must be the only pass")
        return passes
    if focuses is not None:
        for p in passes:
            if isinstance(p, FindPass) and p.focus is not None and p.focus not in focuses:
                raise ValueError(f"variant {name}: focus {p.focus!r} is not one of {tuple(focuses)}")
    if any(isinstance(p, SinglePass) for p in passes) and len(passes) != 1:
        raise ValueError(f"variant {name}: a single pass must be the only pass")
    closing = (VerifyPass, JudgePass, PoolPass, WinnowPass, SinglePass)
    sources = (FindPass, StoredPass)
    if sum(isinstance(p, closing) for p in passes) != 1 or not isinstance(passes[-1], closing):
        raise ValueError(f"variant {name}: there must be exactly one verify, judge, single, pool or winnow pass, and it must be last")
    if parallel and sum(isinstance(p, FindPass) for p in passes) < 2:
        raise ValueError(f"variant {name}: parallel needs at least two find passes")
    if isinstance(passes[-1], (VerifyPass, JudgePass, PoolPass, WinnowPass)) and not any(isinstance(p, sources) for p in passes):
        raise ValueError(f"variant {name}: a verify, judge, pool or winnow pass needs at least one find or stored pass")
    for number, p in enumerate(passes):
        earlier = passes[:number]
        if isinstance(p, FindPass) and p.visibility == "mapped" and not any(isinstance(e, MapPass) for e in earlier):
            raise ValueError(f"variant {name}: visibility mapped needs an earlier map pass")
        if isinstance(p, FindPass) and p.seed == "previous" and not any(isinstance(e, sources) for e in earlier):
            raise ValueError(f"variant {name}: seed previous needs an earlier find pass")
    return passes


def check_fallback(name: str, passes: tuple[Pass, ...], fallback: tuple[Pass, ...]) -> None:
    """Check that a plan pass has a fallback to run when the plan fails, that only a plan pass has one, and that the fallback plans nothing."""
    planned = isinstance(passes[0], PlanPass)
    if planned and not fallback:
        raise ValueError(f"variant {name}: a plan pass needs a fallback")
    if fallback and not planned:
        raise ValueError(f"variant {name}: a fallback goes with a plan pass")
    if any(isinstance(p, PlanPass) for p in fallback):
        raise ValueError(f"variant {name}: a fallback cannot hold a plan pass")


def mapped_only(checkout: Path, mapped: frozenset[str], roots: tuple[Path, ...]):
    """A PreToolUse hook that refuses Read, Grep and Glob outside the mapped files and the given folders."""
    files = {(checkout / p).resolve() for p in mapped}

    async def check(input: dict, tool_use_id: str | None, context: Any) -> dict:
        args = input["tool_input"]
        raw = args.get("file_path") or args.get("path")
        if raw is not None:
            path = (checkout / raw).resolve()
            if path in files or any(path.is_relative_to(root) for root in roots):
                return {}
        return {"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "This pass reads only the mapped files. Name a mapped file as the path.",
        }}

    return check


def _follow_up(queue: HunkQueue) -> str | None:
    left = queue.unrecorded()
    if not left:
        return None
    handed = [h.id for h in left if h.id in queue.handed()]
    untaken = len(left) - len(handed)
    where = ", ".join(handed + ([f"{untaken} not taken yet"] if untaken else []))
    return f"{len(left)} hunks are not recorded: {where}. Take and record them, then answer again with every candidate."


def with_follow_ups(queue: HunkQueue, client_class=ClaudeSDKClient):
    """A query function that, while hunks are unrecorded, asks again in the same session, at most twice."""

    async def run(prompt: str, options: ClaudeAgentOptions) -> AsyncIterator:
        client = client_class(options)
        await client.connect()
        try:
            await client.query(prompt)
            for turn in range(MAX_FOLLOW_UPS + 1):
                result: ResultMessage | None = None
                async for message in client.receive_response():
                    yield message
                    if isinstance(message, ResultMessage):
                        result = message
                note = _follow_up(queue)
                if result is None or result.is_error or note is None or turn == MAX_FOLLOW_UPS:
                    return
                await client.query(note)
        finally:
            await client.disconnect()

    return run


@dataclass
class _Passes:
    request: Request
    variant: PipelineVariant
    policy: Policy
    plugin: Path
    inputs: Path
    transcript: Path
    diff: str
    usage: list[Usage] = field(default_factory=list)
    pool: list[Finding] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)
    mapped: frozenset[str] = frozenset()
    results: Path | None = None
    rulings: str | None = None
    focuses: dict[str, str] = field(default_factory=dict)
    guidance: str = ""
    strategy: str = ""
    finds_ok: int = 0
    failed_finds: list[str] = field(default_factory=list)
    unruled: int = 0

    def _options(self, p: Pass, tools: tuple[str, ...], schema: dict) -> ClaudeAgentOptions:
        base = agent._options(
            self.request, self.variant, [self.plugin], p.model, tools, schema, self.inputs, self.request.max_turns
        )
        return dataclasses.replace(base, effort=p.effort)

    def _write_candidates(self) -> None:
        (self.inputs / "candidates.json").write_text(Candidates(findings=self.pool).model_dump_json(indent=2))

    async def map(self, p: MapPass) -> None:
        options = self._options(p, agent.CONTEXT_TOOLS, ContextMap.model_json_schema())
        prompt = agent.CONTEXT_PROMPT.format(scope=agent._scope(self.request), shell=agent._shell(agent.CONTEXT_TOOLS))
        context, used = await agent.ask(prompt, options, ContextMap, self.policy, self.request.timeout_s, self.transcript, "map")
        (self.inputs / "context.json").write_text(context.model_dump_json(indent=2))
        self.usage.append(used)
        self.notes.append(agent.CONTEXT_NOTE)
        self.mapped = frozenset({h.path for h in hunks(self.diff, "forward")} | {c.site.path for c in context.connections})

    def _units(self, p: FindPass) -> list[tuple[str, str, list[Hunk]]]:
        ordered = hunks(self.diff, p.order, p.chunk)
        scope = agent._scope(self.request)
        if p.split == "whole":
            return [("", scope, ordered)]
        paths = list(dict.fromkeys(h.path for h in ordered))
        return [(f":{path}", f"{scope}, limited to the file {path}", [h for h in ordered if h.path == path]) for path in paths]

    def _applies(self, p: FindPass) -> bool:
        match p.when:
            case "code":
                return touches_code(self.diff)
            case "docs":
                return touches_docs(self.diff)
            case _:
                return True

    async def find(self, p: FindPass, number: int, into: list[Finding] | None = None) -> None:
        into = self.pool if into is None else into
        if not self._applies(p):
            with self.transcript.open("a") as out:
                out.write(json.dumps({"pass": f"find-{number}", "skipped": p.when}) + "\n")
            return
        schema = Candidates.model_json_schema(schema_generator=findings._StrictSchema)
        blind = p.visibility == "mapped"
        served = tuple(t for t in p.tools if t == "hunks" or not blind)
        tools = (*(BLIND_TOOLS if blind else self.request.allowed_tools), *(name for t in served for name in TOOL_NAMES[t]))
        for suffix, scope, unit in self._units(p):
            label = f"find-{number}{suffix}"
            queue = HunkQueue(unit) if "hunks" in p.tools else None
            options = self._options(p, tools, schema)
            if served:
                options = dataclasses.replace(options, mcp_servers={SERVER: server(self.request.checkout, queue)})
            if blind:
                check = mapped_only(self.request.checkout.resolve(), self.mapped, (self.inputs.resolve(), self.plugin.resolve()))
                options = dataclasses.replace(options, hooks={"PreToolUse": [HookMatcher(matcher="Read|Grep|Glob", hooks=[check])]})
            files = [*self.notes, *([SEED_NOTE] if p.seed == "previous" else [])]
            if p.seed == "previous":
                self._write_candidates()
            prompt = self.request.ask + "\n\n" + FIND_PROMPT.format(
                scope=scope, shell=agent._shell(tools), hunks=HUNK_NOTE if queue else "",
                focus=FOCUS_NOTE.format(paragraph=self.focuses[p.focus]) if p.focus else "", inputs=self.inputs,
                files="\n".join(files) or "- none",
            )
            candidates, used = await agent.ask(
                prompt, options, Candidates, self.policy, self.request.timeout_s, self.transcript, label,
                with_follow_ups(queue) if queue else query,
            )
            self.usage.append(used)
            into += candidates.findings
            if queue:
                line = {"pass": label, "hunks_recorded": queue.recorded(), "hunks_total": queue.total()}
                with self.transcript.open("a") as out:
                    out.write(json.dumps(line) + "\n")

    def stored(self, p: StoredPass) -> None:
        """Add the stored candidates of this slot's case, repeat and round from the named batch and variant to the pool."""
        slot = self.request.slot
        if slot is None or self.results is None:
            raise NoReview("a stored pass needs the run's slot and results folder")
        source = Slot(p.variant, slot.case, slot.repeat, slot.round)
        store = Store(self.results, p.batch)
        if not store.has_run(source):
            raise NoReview(f"no stored run of {source} in batch {p.batch}")
        stored = store.load_run(source)
        found = stored.review.findings if stored.candidates is None else stored.candidates
        self.pool += [f for f in found if p.keys is None or f.key in p.keys]

    def _reading_tools(self) -> tuple[str, ...]:
        return (*self.request.allowed_tools, *TOOL_NAMES["references"], *TOOL_NAMES["complexity"])

    async def verify(self, p: VerifyPass) -> Review:
        self._write_candidates()
        files = ["- candidates.json lists the candidates from the earlier passes."]
        if self.request.prior is not None:
            (self.inputs / "prior.json").write_text(self.request.prior.model_dump_json(indent=2))
            files.append(agent.PRIOR_NOTE)
        tools = self._reading_tools()
        options = dataclasses.replace(
            self._options(p, tools, findings.output_schema()), mcp_servers={SERVER: server(self.request.checkout, None)}
        )
        prompt = self.request.ask + "\n\n" + VERIFY_PROMPT.format(
            scope=agent._scope(self.request), shell=agent._shell(tools), inputs=self.inputs, files="\n".join(files)
        )
        answer, used = await agent.ask(prompt, options, Review, self.policy, self.request.timeout_s, self.transcript, "verify")
        self.usage.append(used)
        return answer

    async def _tolerated[T](self, line: dict[str, Any], call: Coroutine[Any, Any, T]) -> T | NoReview:
        """The call's result, or the NoReview after a transcript line naming the failure when the query ended without an answer.

        A billing stop, a rejected credential or a rate limit is not tolerated: it stops the run.
        """
        try:
            return await call
        except NoReview as error:
            with self.transcript.open("a") as out:
                out.write(json.dumps({**line, "failed": str(error)}) + "\n")
            return error

    async def _find_tolerated(self, p: FindPass, number: int) -> list[Finding]:
        """The pass's candidates, or none when the pass failed, which drops all of its candidates."""
        found: list[Finding] = []
        if isinstance(await self._tolerated({"pass": f"find-{number}"}, self.find(p, number, found)), NoReview):
            self.failed_finds.append(f"find-{number}")
            return []
        if self._applies(p):
            self.finds_ok += 1
        return found

    def require_finds(self) -> None:
        """Fail the run when it ran find passes and every one of them failed."""
        if self.failed_finds and not self.finds_ok:
            raise NoReview(f"every find pass failed ({len(self.failed_finds)})")

    def failures(self) -> Failures:
        """What the run went on without."""
        return Failures(tuple(self.failed_finds), self.unruled)

    async def find_one(self, p: FindPass, number: int) -> None:
        """Run one find pass and add its candidates to the pool, or drop them all when it fails."""
        self.pool += await self._find_tolerated(p, number)

    async def find_together(self, group: list[tuple[FindPass, int]]) -> None:
        """Run find passes at once, and add their candidates to the pool in pass order. A failed pass adds none."""
        found = await together([self._find_tolerated(p, number) for p, number in group])
        for candidates in found:
            self.pool += candidates

    async def _rule(self, p: JudgePass, tools: tuple[str, ...], candidate: Finding) -> Ruling:
        options = dataclasses.replace(
            self._options(p, tools, Ruling.model_json_schema()), mcp_servers={SERVER: server(self.request.checkout, None)}
        )
        prompt = JUDGE_PROMPT.format(
            ask=self.request.ask, scope=agent._scope(self.request), shell=agent._shell(tools),
            candidate=candidate.model_dump_json(indent=2),
        )
        ruling, used = await agent.ask(prompt, options, Ruling, self.policy, self.request.timeout_s, self.transcript, "judge")
        self.usage.append(used)
        with self.transcript.open("a") as out:
            out.write(json.dumps({"pass": "judge", "key": candidate.key, "ruling": ruling.model_dump()}) + "\n")
        return ruling

    async def judge(self, p: JudgePass) -> Review:
        rulings = await together(
            [self._tolerated({"pass": "judge", "key": c.key}, self._rule(p, self._reading_tools(), c)) for c in self.pool], p.jobs
        )
        if self.pool and all(isinstance(r, NoReview) for r in rulings):
            # With no candidate ruled, the review would be the unfiltered pool with nothing to say so.
            raise NoReview(f"every judge ruling failed: {rulings[0]}")
        # A candidate whose ruling failed stays in its own section, unruled.
        self.unruled += sum(isinstance(r, NoReview) for r in rulings)
        return await self._merge(p, [
            c if isinstance(r, NoReview) else placed(c, r.section())
            for c, r in zip(self.pool, rulings) if isinstance(r, NoReview) or r.section() is not None
        ])

    async def _vote(self, p: WinnowPass, candidate: Finding) -> Bar | OwnerRuling:
        tools = self._reading_tools()
        model = OwnerRuling if p.ask == "examples" else Bar
        options = dataclasses.replace(
            self._options(p, tools, model.model_json_schema()), mcp_servers={SERVER: server(self.request.checkout, None)}
        )
        prompt = self._ruling_prompt(p, ONE_CANDIDATE, candidate.model_dump_json(indent=2))
        vote, used = await agent.ask(prompt, options, model, self.policy, self.request.timeout_s, self.transcript, "winnow")
        self.usage.append(used)
        return vote

    def _ruling_prompt(self, p: WinnowPass, framing: dict[str, str], candidate: str) -> str:
        template = EXAMPLES_PROMPT if p.ask == "examples" else BAR_PROMPT
        return template.format(
            ask=self.request.ask, scope=agent._scope(self.request), shell=agent._shell(self._reading_tools()),
            candidate=candidate, log=f"`git log {self.request.base}..HEAD`" if self.request.base else "`git log`",
            examples=self.rulings, guidance=self.guidance, **framing,
        )

    async def _vote_batch(self, p: WinnowPass, batch: list[Finding]) -> list[OwnerRuling | None]:
        """One vote on up to `batch` candidates in one call: a ruling for each, or None for one the answer leaves out."""
        tools = self._reading_tools()
        options = dataclasses.replace(
            self._options(p, tools, BatchRulings.model_json_schema()), mcp_servers={SERVER: server(self.request.checkout, None)}
        )
        listing = json.dumps([{"id": n, "candidate": c.model_dump(mode="json")} for n, c in enumerate(batch, 1)], indent=2)
        prompt = self._ruling_prompt(p, BATCH_OF_CANDIDATES, listing)
        answer, used = await agent.ask(prompt, options, BatchRulings, self.policy, self.request.timeout_s, self.transcript, "winnow")
        self.usage.append(used)
        # An id the answer gives twice is no ruling on any candidate, since the answer does not say which it meant.
        ids = [r.id for r in answer.rulings]
        by_id = {r.id: r for r in answer.rulings if ids.count(r.id) == 1}
        return [by_id.get(n) for n in range(1, len(batch) + 1)]

    async def _ballots(self, p: WinnowPass) -> tuple[list[list[Bar | OwnerRuling]], NoReview | None]:
        """The votes that ruled on each candidate of the pool, and the first vote call that failed."""
        if p.batch > 1:
            batches = [self.pool[i : i + p.batch] for i in range(0, len(self.pool), p.batch)]
            calls = [
                self._tolerated({"pass": "winnow", "keys": [c.key for c in b]}, self._vote_batch(p, b)) for b in batches for _ in range(p.votes)
            ]
            answers = await together(calls, p.jobs)
            ballots: list[list[Bar | OwnerRuling]] = [[] for _ in self.pool]
            for number, answer in enumerate(answers):
                if isinstance(answer, NoReview):
                    continue
                start = number // p.votes * p.batch
                for offset, ruling in enumerate(answer):
                    if ruling is not None:
                        ballots[start + offset].append(ruling)
        else:
            bars = await together(
                [self._tolerated({"pass": "winnow", "key": c.key}, self._vote(p, c)) for c in self.pool for _ in range(p.votes)], p.jobs
            )
            ballots = [[v for v in bars[i * p.votes : (i + 1) * p.votes] if not isinstance(v, NoReview)] for i in range(len(self.pool))]
            answers = bars
        return ballots, next((a for a in answers if isinstance(a, NoReview)), None)

    async def _gate(self, p: WinnowPass, gate: str, kept: list[Finding]) -> list[Finding]:
        (self.inputs / "kept.json").write_text(Candidates(findings=kept).model_dump_json(indent=2))
        tools = self.request.allowed_tools
        options = self._options(dataclasses.replace(p, model=gate), tools, Keys.model_json_schema())
        prompt = GATE_PROMPT.format(
            ask=self.request.ask, inputs=self.inputs, scope=agent._scope(self.request), shell=agent._shell(tools)
        )
        answer, used = await agent.ask(prompt, options, Keys, self.policy, self.request.timeout_s, self.transcript, "winnow-gate")
        self.usage.append(used)
        return [f for f in kept if f.key in answer.keep]

    async def winnow(self, p: WinnowPass) -> Review:
        if p.ask == "examples" and (self.rulings is None or not self.guidance):
            raise ValueError("an examples winnow needs the owner's rulings and the filter's guidance, read before the first call")
        ballots, failed = await self._ballots(p)
        if self.pool and not any(ballots):
            # With no vote ruled, the review would be the unfiltered pool with nothing to say so.
            raise NoReview(f"every winnow vote failed: {failed or 'no ruling came back'}")
        kept = []
        for candidate, votes in zip(self.pool, ballots):
            line: dict[str, Any] = {"pass": "winnow", "key": candidate.key, "votes": [v.model_dump() for v in votes]}
            if not votes:
                # Every vote failed: the candidate is unruled, which is not the same as ruled out.
                section = candidate.section
                self.unruled += 1
                line |= {"ruled": False, "kept": True, "section": section}
            elif p.ask == "examples":
                section = decided(votes)
                line |= {"ruled": True, "kept": section is not None, "section": section}
            else:
                section = candidate.section if majority_upholds(votes) else None
                line |= {"ruled": True, "kept": section is not None, "section": section}
            with self.transcript.open("a") as out:
                out.write(json.dumps(line) + "\n")
            if section is not None:
                kept.append(placed(candidate, section))
        if p.gate is not None and kept:
            kept = await self._gate(p, p.gate, kept)
            with self.transcript.open("a") as out:
                out.write(json.dumps({"pass": "winnow-gate", "kept": [f.key for f in kept]}) + "\n")
        return await self._merge(p, kept)

    async def _merge(self, p: JudgePass | WinnowPass, kept: list[Finding]) -> Review:
        """Write the review from the findings that stand, merging duplicates and ranking them, with none added or dropped."""
        (self.inputs / "kept.json").write_text(Candidates(findings=kept).model_dump_json(indent=2))
        files = ""
        if self.request.prior is not None:
            (self.inputs / "prior.json").write_text(self.request.prior.model_dump_json(indent=2))
            files = "\n" + agent.PRIOR_NOTE + "\n"
        shell = agent._shell(self.request.allowed_tools)
        options = self._options(p, self.request.allowed_tools, findings.output_schema())
        prompt = MERGE_PROMPT.format(
            ask=self.request.ask, inputs=self.inputs, scope=agent._scope(self.request), shell=shell, files=files
        )
        answer, used = await agent.ask(prompt, options, Review, self.policy, self.request.timeout_s, self.transcript, "merge")
        self.usage.append(used)
        return answer

    async def single(self, p: SinglePass) -> Review:
        files = ["- none"]
        if self.request.prior is not None:
            (self.inputs / "prior.json").write_text(self.request.prior.model_dump_json(indent=2))
            files = [agent.PRIOR_NOTE]
        tools = self.request.allowed_tools
        options = self._options(p, tools, findings.output_schema())
        block = agent.REVIEW_BLOCK.format(
            scope=agent._scope(self.request), shell=agent._shell(tools), inputs=self.inputs, files="\n".join(files)
        )
        answer, used = await agent.ask(
            self.request.ask + "\n\n" + block, options, Review, self.policy, self.request.timeout_s, self.transcript, "single"
        )
        self.usage.append(used)
        return answer

    def _plan_prompt(self, p: PlanPass, named: dict[str, Variant]) -> str:
        request = self.request
        prior = ""
        if request.prior is not None:
            since = request.prior_head
            if since is None:
                changes = "The previous head is not known; read `git log` to see what changed since."
            else:
                try:
                    changes = f"{PRIOR_DIFF_NOTE}\n\n{_cut(tree_diff(request.checkout, since, 'HEAD', 3))}"
                except subprocess.CalledProcessError:
                    changes = PRIOR_GONE_NOTE
            failures = request.prior_failures
            partial = PRIOR_PARTIAL_NOTE.format(what=failures.describe()) if failures else ""
            prior = PRIOR_PLAN_NOTE.format(
                since=since or "unknown", prior=request.prior.model_dump_json(indent=2), partial=partial, changes=changes
            )
        tools = request.allowed_tools
        return PLAN_PROMPT.format(
            ask=request.ask, scope=agent._scope(request), ceiling=p.ceiling_usd, shell=agent._shell(tools),
            diff=_cut(self.diff), prior=prior, strategy=self.strategy,
            finders=(self.plugin / REFERENCES / "finders.md").read_text().strip(), filter=self.guidance,
            menu=MENU + "\n\n" + variant_menu(named),
        )

    async def plan(
        self, p: PlanPass, fallback: tuple[Pass, ...], parallel: bool, named: dict[str, Variant]
    ) -> tuple[tuple[Pass, ...], bool, PlanRecord, Variant | None]:
        """The passes to run, whether their find passes run at once, the record of the plan, and the variant the planner named, if it did: the planner's choice when it is valid, allowed and under the ceiling, else the fallback with the reason."""
        def fell_back(why: str, raw: list[dict[str, Any]], reason: str, cost: float | None):
            return fallback, parallel, PlanRecord(raw, parallel, reason, cost, why), None

        prompt = self._plan_prompt(p, named)
        schema = Plan.model_json_schema()
        asked = await self._tolerated(
            {"pass": "plan"},
            agent.ask(prompt, self._options(p, self.request.allowed_tools, schema), Plan, self.policy, self.request.timeout_s, self.transcript, "plan"),
        )
        if isinstance(asked, NoReview):
            return fell_back(f"the planner gave no answer: {asked.message}", [], "", None)
        plan, used = asked
        self.usage.append(used)
        raw = [q.model_dump(exclude_none=True) for q in plan.passes]
        if plan.variant is not None:
            return self._named(plan, raw, p.ceiling_usd, named, fell_back)
        if not raw:
            return fell_back("the plan names no variant and gives no passes", raw, plan.reason, None)
        try:
            planned = parse_passes("plan", raw, plan.parallel, self.focuses.keys())
        except (ValueError, KeyError, TypeError) as error:
            return fell_back(f"the plan is invalid: {error}", raw, plan.reason, None)
        if (why := refusal(planned)) is not None:
            return fell_back(f"the plan holds {why}", raw, plan.reason, None)
        cost = estimate(planned)
        if cost >= p.ceiling_usd:
            return fell_back(f"the plan is estimated at ${cost:.2f}, not under the ceiling of ${p.ceiling_usd:.2f}", raw, plan.reason, cost)
        return planned, plan.parallel, PlanRecord(raw, plan.parallel, plan.reason, cost, None), None

    def _named(self, plan: Plan, raw: list[dict[str, Any]], ceiling: float, named: dict[str, Variant], fell_back):
        """The variant a plan names, or the fallback when the plan also gives passes, or the variant is unknown, not plannable, a plan variant, or not under the ceiling."""
        name = plan.variant
        chosen = named.get(name)
        if raw:
            why = "the plan names a variant and gives passes"
        elif chosen is None:
            why = f"the plan names the variant {name}, which variants.yaml does not have"
        elif chosen.planner is None:
            why = f"the plan names the variant {name}, which the planner may not name"
        elif isinstance(chosen, PipelineVariant) and isinstance(chosen.passes[0], PlanPass):
            why = f"the plan names the variant {name}, which is a plan variant"
        elif isinstance(chosen, PipelineVariant) and any(isinstance(q, StoredPass) for q in chosen.passes):
            why = f"the plan names the variant {name}, which replays stored runs"
        elif chosen.planner.cost_usd >= ceiling:
            why = f"the variant {name} costs about ${chosen.planner.cost_usd:.2f}, not under the ceiling of ${ceiling:.2f}"
        else:
            return (), False, PlanRecord([], False, plan.reason, chosen.planner.cost_usd, None, name), chosen
        return fell_back(why, raw, plan.reason, chosen.planner.cost_usd if chosen and chosen.planner else None)

    async def execute(self, todo: tuple[Pass, ...], parallel: bool) -> Run:
        """Run the passes in order. The last pass's review is the run's review."""
        group: list[tuple[FindPass, int]] = []
        for number, p in enumerate(todo, 1):
            if parallel and isinstance(p, FindPass) and p.seed == "none":
                group.append((p, number))
                continue
            await self.find_together(group)
            group = []
            if not isinstance(p, FindPass):
                self.require_finds()
            match p:
                case MapPass():
                    await self.map(p)
                case FindPass():
                    await self.find_one(p, number)
                case StoredPass():
                    self.stored(p)
                case JudgePass():
                    return Run(await self.judge(p), self.usage, self.pool, self.failures())
                case WinnowPass():
                    return Run(await self.winnow(p), self.usage, self.pool, self.failures())
                case PoolPass():
                    return Run(pooled(self.pool), self.usage, failures=self.failures())
                case VerifyPass():
                    return Run(await self.verify(p), self.usage, self.pool, self.failures())
                case SinglePass():
                    return Run(await self.single(p), self.usage, failures=self.failures())
        raise AssertionError("parse_passes guarantees a closing pass")


def _cut(diff: str) -> str:
    """The diff, cut at DIFF_BUDGET characters with a note saying so."""
    if len(diff) <= DIFF_BUDGET:
        return diff
    return f"{diff[:DIFF_BUDGET]}\n[The diff is cut here: {DIFF_BUDGET} of {len(diff)} characters are shown. Read the rest with git diff.]"


async def review(
    request: Request, variant: PipelineVariant, policy: Policy, work: Path, transcript: Path, code: Path
) -> Run:
    """Run the variant's passes in order, or the planner's passes in their place for a plan variant. The last pass's review is the run's review.

    `code` is the code tree whose evals hold the owner's rulings. The run's own case, when it has a slot, is left out of them.
    """
    plugin = agent.materialize_plugin(variant.plugin, work / "plugin")
    inputs = work / "inputs"
    inputs.mkdir(parents=True, exist_ok=True)
    passes = _Passes(
        request, variant, policy, plugin, inputs, transcript, git_diff(request.checkout, request.base, "HEAD", 3),
        # A harness attempt's work folder is <results>/batches/<batch>/.work/<attempt>; only a stored pass reads results.
        results=work.parents[3] if any(isinstance(p, StoredPass) for p in (*variant.passes, *variant.fallback)) else None,
    )
    todo, parallel, plan = variant.passes, variant.parallel, None
    if isinstance(variant.passes[0], PlanPass):
        passes.focuses, passes.guidance, passes.strategy = load_focuses(plugin), load_filter(plugin), load_strategy(code)
        todo, parallel, plan, chosen = await passes.plan(variant.passes[0], variant.fallback, variant.parallel, load_named(code))
        if chosen is not None:
            # A named variant runs as the harness runs it, in its own work folder, with the planner's cost added.
            if isinstance(chosen, PipelineVariant):
                run = await review(request, chosen, policy, work / "named", transcript, code)
            else:
                run = await agent.review(request, chosen, policy, work / "named", transcript)
            if (work / "named" / "artifacts").exists():
                # The runner saves the attempt's artifacts from work/artifacts.
                shutil.copytree(work / "named" / "artifacts", work / "artifacts", dirs_exist_ok=True)
            return dataclasses.replace(run, usage=[*passes.usage, *run.usage], plan=plan)
    elif any(isinstance(p, FindPass) and p.focus for p in todo):
        passes.focuses = load_focuses(plugin)
    if any(isinstance(p, WinnowPass) and p.ask == "examples" for p in todo):
        passes.guidance = load_filter(plugin)
        passes.rulings = owner_rulings(code, request.slot.case if request.slot else None)
    return dataclasses.replace(await passes.execute(todo, parallel), plan=plan)
