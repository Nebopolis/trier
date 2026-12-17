"""The CI entry point: review the checked-out pull request and write the report and its inline comments as JSON."""

import asyncio
import dataclasses
import json
import os
import sys
import tempfile
from pathlib import Path

import yaml
from claude_agent_sdk import RateLimitInfo

from . import agent, diff, pipeline, render
from .agent import RateLimited, Request
from .batches import load_variants
from .pipeline import PipelineVariant
from .pull import CI_TOOLS, MAX_TURNS, TIMEOUT_S, PullRequest, ask_for


class CiPolicy:
    """Accepts any credential, and stops on a rejected rate limit."""

    def check_auth(self, source: str) -> None:
        """Accept any credential."""

    def on_rate_limit(self, info: RateLimitInfo) -> None:
        """Raise RateLimited when the limit is hit."""
        if info.status == "rejected":
            raise RateLimited(info.resets_at)


CI_VARIANT = "ci-planned-sonnet"


def ci_variant(repo: Path) -> PipelineVariant:
    """The variant CI runs, from the checkout's review/variants.yaml, which the harness reads too."""
    defs = yaml.safe_load((repo / "review" / "variants.yaml").read_text())
    found = [d for d in defs if d["name"] == CI_VARIANT]
    if len(found) != 1:
        raise ValueError(f"{repo / 'review' / 'variants.yaml'} must define exactly one variant named {CI_VARIANT}, and has {len(found)}")
    [variant] = load_variants(found, repo)
    if not isinstance(variant, PipelineVariant):
        raise ValueError(f"the {CI_VARIANT} variant must be a pipeline variant")
    return variant


def prior_review(path: str | None) -> render.Prior | None:
    """What the newest comment render can read carries, from the JSON list of the bot's comments, newest first, at `path`; or None, with stderr saying why this is a first review."""
    if path is None:
        print("no earlier comments: a first review", file=sys.stderr)
        return None
    try:
        bodies = [c["body"] for c in json.loads(Path(path).read_text())]
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"earlier comments unusable, so a first review: {error}", file=sys.stderr)
        return None
    for body in bodies:
        try:
            return render.read_report(body)
        except (ValueError, TypeError):
            continue
    print("no earlier comment carries a readable review: a first review", file=sys.stderr)
    return None


def main(out: Path) -> None:
    """Review the pull request named by BASE, PR_NUMBER, PR_TITLE and PR_BODY in the current checkout, and write the result to `out`.

    TRIER_REPO names the trier checkout whose variants and guidance the review uses, by default the current one.
    """
    repo = Path.cwd()
    trier = Path(os.environ.get("TRIER_REPO", repo)).expanduser()
    base = os.environ["BASE"]
    pull = PullRequest(int(os.environ["PR_NUMBER"]), os.environ["PR_TITLE"], os.environ["PR_BODY"])
    variant = ci_variant(trier)
    head = os.environ.get("HEAD_SHA")
    prior = prior_review(os.environ.get("PRIOR_REPORT"))
    request = Request(
        repo, base, ask_for(pull), prior and prior.review, CI_TOOLS, MAX_TURNS, TIMEOUT_S, None, prior and prior.head, prior and prior.failures
    )
    with tempfile.TemporaryDirectory() as work:
        work = Path(work)
        try:
            run = asyncio.run(pipeline.review(request, variant, CiPolicy(), work, work / "transcript.jsonl", trier))
        except agent.ReviewError as error:
            sys.exit(f"the review gave no report: {error}")
    cost = sum(u.cost_usd for u in run.usage)
    print(f"{sum(u.turns for u in run.usage)} turns, ${cost:.2f}", file=sys.stderr)
    comments = [dataclasses.asdict(c) for c in render.inline(run.review, diff.changed_lines(repo, base))]
    report = render.comment(run.review, run.failures, run.plan, head)
    out.write_text(json.dumps({"report": report, "comments": comments, "action_items": len(render.action_items(run.review))}))
