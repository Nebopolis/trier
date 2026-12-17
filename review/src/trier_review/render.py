"""The only place a Review becomes text a person reads."""

import base64
import gzip
import json
import re
import sys
import zlib
from collections import Counter
from dataclasses import dataclass
from typing import NamedTuple

from .agent import Failures, PlanRecord
from .diff import ChangedLines
from .findings import ActionItem, AlreadyThere, KnownLimit, Review, Site, Size, Span, Status


@dataclass(frozen=True)
class InlineComment:
    """A comment on one line of the pull request's diff."""

    path: str
    line: int
    body: str


def _place(site: Site) -> str:
    if site.line is None:
        return site.path
    end = f"-{site.end_line}" if site.end_line is not None else ""
    return f"{site.path}:{site.line}{end}"


def _cell(text: str) -> str:
    return text.replace("|", "\\|").replace("\n", " ")


def _span(span: Span) -> str:
    return str(span.low) if span.low == span.high else f"{span.low}-{span.high}"


def _size(size: Size) -> str:
    kinds = [("code", size.code), ("tests", size.tests), ("docs", size.docs)]
    shown = [(name, lines) for name, lines in kinds if lines.added.high or lines.removed.high]
    return ", ".join(f"{name} +{_span(lines.added)}/-{_span(lines.removed)}" for name, lines in shown) or "no lines"


def action_items(review: Review) -> list[ActionItem]:
    """The findings a change is asked to act on."""
    return [f for f in review.findings if isinstance(f, ActionItem)]


def _counts(review: Review) -> str:
    items = action_items(review)
    kinds = ", ".join(f"{sum(i.kind == kind for i in items)} {kind}" for kind in sorted({i.kind for i in items}))
    there = sum(isinstance(f, AlreadyThere) for f in review.findings)
    limits = sum(isinstance(f, KnownLimit) for f in review.findings)
    line = f"{len(items)} action items" + (f" ({kinds})" if kinds else "")
    line += f", {there} already there, {limits} known limits"
    if review.resolved or any(f.status is Status.open for f in review.findings):
        still = sum(f.status is Status.open for f in review.findings)
        line += f", {len(review.resolved)} resolved, {still} still open, {len(review.findings) - still} new"
    return line


def _detail(number: int, item: ActionItem) -> str:
    sites = "\n".join(f"- {_place(s)}" for s in item.sites)
    depends = ", ".join(item.depends_on) or "none"
    anchor = f" Compared with: {item.size.anchor}" if item.size.anchor else ""
    return (
        f"<details><summary>{number}. {item.title}</summary>\n\n"
        f"Scenario ({item.basis}): {item.scenario}\n\n"
        f"Sites:\n{sites}\n\n"
        f"Goal: {item.goal}\n\n"
        f"Done when: {item.done_when}\n\n"
        f"Proposed shape: {item.proposed_shape}\n\n"
        f"Size: {_size(item.size)}. Sites: {item.size.sites}{anchor}\n\n"
        f"Depends on: {depends}\n\n</details>"
    )


def _block(title: str, lines: list[str]) -> list[str]:
    if not lines:
        return []
    return [f"<details><summary>{title}</summary>\n\n" + "\n".join(f"- {line}" for line in lines) + "\n\n</details>"]


def _plan_line(plan: PlanRecord) -> str:
    if plan.fallback is not None:
        line = f"**Planner:** the standard passes ran, not a plan: {plan.fallback}."
    elif plan.variant is not None:
        line = f"**Planner:** ran the {plan.variant} variant, estimated ${plan.estimate_usd:.2f}."
    else:
        kinds = Counter(p["kind"] for p in plan.passes)
        line = f"**Planner:** ran {', '.join(f'{n} {kind}' for kind, n in kinds.items())}, estimated ${plan.estimate_usd:.2f}."
    return f"{line} Reason: {plan.reason}" if plan.reason else line


COMMENT_LIMIT = 65_536
_TAG = "trier-review:v1"
_BLOCK = re.compile(rf"<!-- {re.escape(_TAG)} ([A-Za-z0-9+/=]+) -->\s*\Z")


class Prior(NamedTuple):
    """What a posted report carries: the head it reviewed, the review, and what the run went on without."""

    head: str
    review: Review
    failures: Failures


def _carrier(review: Review, failures: Failures, head: str) -> str:
    payload = json.dumps(
        {"head": head, "review": review.model_dump(mode="json"), "failures": {"passes": list(failures.passes), "unruled": failures.unruled}}
    )
    return f"<!-- {_TAG} {base64.b64encode(gzip.compress(payload.encode())).decode()} -->"


def read_report(text: str) -> Prior:
    """The head, review and failures a posted report carries, or a ValueError saying why it carries none."""
    found = _BLOCK.search(text)
    if found is None:
        raise ValueError("the report has no trier-review block")
    try:
        payload = json.loads(gzip.decompress(base64.b64decode(found.group(1), validate=True)))
        failed = payload.get("failures", {})
        return Prior(str(payload["head"]), Review.model_validate(payload["review"]), Failures(tuple(failed.get("passes", ())), int(failed.get("unruled", 0))))
    except (ValueError, OSError, EOFError, KeyError, TypeError, AttributeError, zlib.error) as error:
        raise ValueError(f"the report's trier-review block does not decode: {error}") from error


def comment(review: Review, failures: Failures = Failures(), plan: PlanRecord | None = None, head: str | None = None) -> str:
    """The review as one pull request comment in Markdown, saying so first when the run went on without a find pass or a ruling, and ending with the planner's line when a planner chose the passes. Given the reviewed head, it ends with the hidden block the next review reads, left out when it would pass GitHub's limit."""
    items = action_items(review)
    parts = [review.verdict, _counts(review)]
    if failures:
        parts.insert(0, f"**Partial review:** {failures.describe()}.")
    if review.growth:
        parts.append(f"Growth: {review.growth}")
    if items:
        rows = [f"| {n} | {i.kind} | {_cell(i.title)} | {_place(i.sites[0])} | {_cell(_size(i.size))} |" for n, i in enumerate(items, 1)]
        parts.append("\n".join(["| # | Kind | Title | Site | Size |", "|---|---|---|---|---|", *rows]))
        parts.extend(_detail(n, i) for n, i in enumerate(items, 1))
    there = [f"{f.title} ({_place(f.sites[0])}): {f.scenario}" for f in review.findings if isinstance(f, AlreadyThere)]
    limits = [f"{f.title} ({_place(f.sites[0])}): {f.case} Cost: {f.cost}" for f in review.findings if isinstance(f, KnownLimit)]
    parts.extend(_block("Already there", there))
    parts.extend(_block("Known limits", limits))
    parts.extend(_block("Not checked", review.not_checked))
    if plan is not None:
        parts.append(_plan_line(plan))
    if head is not None:
        block = _carrier(review, failures, head)
        if len("\n\n".join([*parts, block])) > COMMENT_LIMIT:
            print("the report is too long to carry the review block, so the next review will not see it", file=sys.stderr)
        else:
            parts.append(block)
    return "\n\n".join(parts)


def inline(review: Review, changed: ChangedLines) -> list[InlineComment]:
    """One comment per action item, on its first site the diff shows."""
    comments = []
    for item in action_items(review):
        site = next((s for s in item.sites if s.line is not None and changed.shows(s.path, s.line)), None)
        if site is not None:
            body = (
                f"**{item.title}** ({item.kind})\n\n{item.scenario}\n\n"
                f"Goal: {item.goal}\n\nDone when: {item.done_when}\n\nProposed shape: {item.proposed_shape}"
            )
            comments.append(InlineComment(site.path, site.line, body))
    return comments
