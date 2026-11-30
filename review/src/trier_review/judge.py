"""Model calls that score a run. They use no tools."""

from collections import Counter

from claude_agent_sdk import ClaudeAgentOptions
from pydantic import BaseModel, Field

from .agent import NoReview, Policy, ask
from .cases import Grader, LedgerEntry
from .findings import Review

# Sonnet's verdicts on these criteria vary between identical calls; Opus's hold.
JUDGE_MODEL = "claude-opus-5-5"
JUDGE_TIMEOUT_S = 300


class Verdict(BaseModel):
    """A judge's answer for one grader."""

    # The reason comes first so the judge weighs the report before it commits to a verdict.
    reason: str = Field(description="What in the report meets or misses each part of the criterion, in one or two sentences.")
    passed: bool = Field(description="True when the reason finds every part of the criterion met.")


class Match(BaseModel):
    """Which ledger entry one finding describes."""

    finding: str = Field(description="The key of the finding.")
    reason: str = Field(description="One sentence on which ledger entry describes the same problem, or why none fits.")
    entry: str | None = Field(description="The key of the ledger entry the reason names, or null when it names none.")


class Matches(BaseModel):
    """One match per finding."""

    matches: list[Match]


def _options(schema: dict) -> ClaudeAgentOptions:
    return ClaudeAgentOptions(
        model=JUDGE_MODEL, tools=[], setting_sources=[], permission_mode="dontAsk", max_turns=3,
        output_format={"type": "json_schema", "schema": schema},
    )


async def grade(report: str, grader: Grader, policy: Policy) -> Verdict:
    """Judge whether a rendered report meets one criterion, which stands on its own."""
    prompt = f"You judge a code review report against one criterion.\n\nCriterion:\n{grader.criterion}\n\nReport:\n{report}"
    verdict, _ = await ask(prompt, _options(Verdict.model_json_schema()), Verdict, policy, JUDGE_TIMEOUT_S)
    return verdict


async def match(review: Review, entries: list[LedgerEntry], policy: Policy) -> list[Match]:
    """Say which ledger entry, if any, each finding of the review describes."""
    listed = "\n".join(f"- {e.key}: {e.title} ({', '.join(e.files)}). {e.note}" for e in entries)
    found = "\n".join(
        f"- {f.key}: {f.title} ({', '.join(s.path for s in f.sites)})" for f in review.findings
    )
    prompt = (
        "A code review has findings. A ledger lists known problems. For each finding, name the ledger entry "
        "that describes the same problem, or null when none does. Several findings may name one entry.\n\n"
        f"Ledger:\n{listed}\n\nFindings:\n{found}"
    )
    answer, _ = await ask(prompt, _options(Matches.model_json_schema()), Matches, policy, JUDGE_TIMEOUT_S)
    named = Counter(m.finding for m in answer.matches)
    wanted = {f.key for f in review.findings}
    problems = [
        f"{label}: {', '.join(sorted(keys))}" for label, keys in (
            ("missing findings", wanted - named.keys()),
            ("unknown findings", named.keys() - wanted),
            ("findings matched twice", {k for k, n in named.items() if n > 1}),
            ("unknown entries", {m.entry for m in answer.matches if m.entry is not None} - {e.key for e in entries}),
        ) if keys
    ]
    if problems:
        raise NoReview("the judge's matches do not fit the review and ledger. " + "; ".join(problems))
    return answer.matches
