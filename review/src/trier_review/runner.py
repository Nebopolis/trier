"""The matrix of variants, cases, repeats and rounds."""

import asyncio
import shutil
import time
import uuid
from collections.abc import Awaitable, Callable, Coroutine, Iterable
from datetime import UTC, datetime
from typing import Any, Protocol

from claude_agent_sdk import RateLimitInfo

from . import agent, cases, pipeline
from .agent import (
    AuthNotAllowed, NoReview, Policy, RateLimited, Request, ReviewError, Run, Variant, WouldSpendCredits,
)
from .cases import Case
from .findings import Review
from .pipeline import PipelineVariant
from .store import RunMeta, Slot, Store

RESET_MARGIN_S = 60


class Clock(Protocol):
    """Time, so a test can run a rate-limit wait without waiting."""

    def now(self) -> float:
        """Seconds since the Unix epoch."""

    async def sleep(self, s: float) -> None:
        """Wait for `s` seconds."""


class SystemClock:
    """The real clock."""

    def now(self) -> float:
        """Seconds since the Unix epoch."""
        return time.time()

    async def sleep(self, s: float) -> None:
        """Wait for `s` seconds."""
        await asyncio.sleep(s)


class SubscriptionPolicy:
    """Runs only on a claude.ai login, never on an API key or on paid overage credits."""

    def check_auth(self, source: str) -> None:
        """Raise AuthNotAllowed unless the credential is a claude.ai login."""
        if source != "none":
            raise AuthNotAllowed(f"the run would use {source!r}, not a claude.ai login")

    def on_rate_limit(self, info: RateLimitInfo) -> None:
        """Raise when the limit is hit: WouldSpendCredits if overage would pay for it, else RateLimited."""
        if info.status == "rejected":
            if info.overage_status in ("allowed", "allowed_warning"):
                raise WouldSpendCredits("the subscription limit is hit and overage credits would pay")
            raise RateLimited(info.resets_at)


async def wait_out_rate_limits[T](call: Callable[[], Awaitable[T]], clock: Clock, log: Callable[[str], None]) -> T:
    """Await `call`, and when it hits a rate limit, wait for the reset and call it again. A limit with no reset time is raised."""
    while True:
        try:
            return await call()
        except RateLimited as limit:
            if limit.resets_at is None:
                raise
            log(str(limit))
            await clock.sleep(max(0.0, limit.resets_at + RESET_MARGIN_S - clock.now()))


async def _attempt(
    case: Case, variant: Variant, slot: Slot, prior: Review | None, store: Store, policy: Policy,
    clock: Clock, review_fn, log: Callable[[str], None],
):
    async def once() -> Run:
        # The attempt's transcript stays in its work folder until the store takes it with the run or the failure,
        # so an attempt that dies leaves nothing beside an earlier run.
        work = store.root / ".work" / uuid.uuid4().hex
        transcript = work / "transcript.jsonl"
        started = clock.now()
        try:
            base = cases.checkout(case, slot.round, work / "repo")
            replay = case.source if isinstance(case.source, cases.Replay) else None
            prior_head = replay.heads[slot.round - 1] if replay and prior is not None and slot.round > 0 else None
            request = Request(
                work / "repo", base, case.ask, prior, case.settings.allowed_tools, case.settings.max_turns,
                case.settings.timeout_s, slot, prior_head,
            )
            log(f"start {slot}")
            run = await review_fn(request, variant, policy, work, transcript)
            head = case.source.heads[slot.round] if isinstance(case.source, cases.Replay) else None
            meta = RunMeta(head, datetime.fromtimestamp(started, UTC).isoformat())
            store.save_run(slot, run, meta, transcript, work / "artifacts")
            return run
        except ReviewError as error:
            store.save_failure(slot, str(error), transcript)
            raise
        finally:
            shutil.rmtree(work, ignore_errors=True)

    run = await wait_out_rate_limits(once, clock, log)
    cost = sum(u.cost_usd for u in run.usage)
    log(f"end {slot} cost ${cost:.2f}, {sum(u.turns for u in run.usage)} turns, {sum(u.seconds for u in run.usage):.0f} s")
    return run


async def _chain(
    case: Case, variant: Variant, repeat: int, store: Store, policy: Policy, clock: Clock, review_fn,
    log: Callable[[str], None], gate: asyncio.Semaphore,
) -> None:
    prior: Review | None = None
    for round in range(cases.rounds(case)):
        slot = Slot(variant.name, case.name, repeat, round)
        if store.has_run(slot):
            prior = store.load_run(slot).review
            continue
        async with gate:
            try:
                prior = (await _attempt(case, variant, slot, prior, store, policy, clock, review_fn, log)).review
            except NoReview as error:
                # One run's failure is that variant's outcome; its later rounds need its review, so only this chain stops.
                log(f"failed {slot}: {error}")
                return


async def run(
    cases: list[Case], variants: list[Variant], repeats: int, store: Store, policy: Policy, clock: Clock, jobs: int,
    review_fn=agent.review, pipeline_fn=pipeline.review, log: Callable[[str], None] = print,
) -> None:
    """Run every variant on every case `repeats` times, skipping each slot that has a run. A run with no review stops only its own chain; a billing stop or a rate limit with no reset stops everything."""
    async def review_fn_for(request, variant, policy, work, transcript) -> Run:
        if isinstance(variant, PipelineVariant):
            return await pipeline_fn(request, variant, policy, work, transcript, store.code)
        return await review_fn(request, variant, policy, work, transcript)

    gate = asyncio.Semaphore(jobs)
    await until_first_failure(
        _chain(case, variant, repeat, store, policy, clock, review_fn_for, log, gate)
        for variant in variants for case in cases for repeat in range(repeats)
    )


async def until_first_failure(work: Iterable[Coroutine[Any, Any, None]]) -> None:
    """Run each coroutine as a task. The first ReviewError cancels the rest and is raised on its own."""
    try:
        async with asyncio.TaskGroup() as group:
            for coroutine in work:
                group.create_task(coroutine)
    except* ReviewError as failed:
        raise failed.exceptions[0] from None
