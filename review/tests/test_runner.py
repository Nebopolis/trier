import asyncio

import pytest
from builders import item, review
from trier_review.agent import NoReview, RateLimited, Run, Usage, Variant
from trier_review.cases import Case, Scaffold, ScaffoldStep, Settings
from trier_review.runner import SubscriptionPolicy, run, wait_out_rate_limits
from trier_review.store import Slot, Store


class FakeClock:
    def __init__(self):
        self.time = 1_000.0
        self.slept: list[float] = []

    def now(self) -> float:
        return self.time

    async def sleep(self, s: float) -> None:
        self.slept.append(s)
        self.time += s


class FakeReview:
    def __init__(self, failures: list[Exception]):
        self.failures = failures
        self.calls = 0

    async def __call__(self, request, variant, policy, work, transcript):
        self.calls += 1
        if self.failures:
            raise self.failures.pop(0)
        return Run(review(item()), [Usage("m", 0.5, 3, 1.0, "none")])


def make_case(tmp_path):
    files = tmp_path / "files"
    files.mkdir()
    (files / "a.txt").write_text("a")
    step = ScaffoldStep("main", files, "Initial commit", "2026-11-02T10:00:00Z")
    return Case("synthetic", "ask", Settings((), 1, 1, ()), Scaffold((step,), None), ())


def make_store(tmp_path):
    return Store(tmp_path / "out", "b")


def go(case, store, fake, repeats=1, clock=None):
    variant = Variant("v", "m", None, None, store.results)
    asyncio.run(run([case], [variant], repeats, store, SubscriptionPolicy(), clock or FakeClock(), 1, review_fn=fake, log=lambda _: None))


def test_a_failed_attempt_keeps_its_transcript_a_dying_one_keeps_none_and_a_later_run_replaces_the_failure(tmp_path):
    store = make_store(tmp_path)
    case = make_case(tmp_path)
    folder = store.root / "runs" / "v" / "synthetic" / "rep0" / "round0"

    def review_fn(line, outcome):
        async def fn(request, variant, policy, work, transcript):
            transcript.write_text(line)
            if isinstance(outcome, Exception):
                raise outcome
            return outcome
        return fn

    with pytest.raises(ExceptionGroup):
        go(case, store, review_fn("killed", RuntimeError("killed")))
    assert not list(store.root.glob("runs/**/*transcript*"))

    go(case, store, review_fn("failed", NoReview("no answer")))
    assert (folder / "failed-transcript.jsonl").read_text() == "failed"

    go(case, store, review_fn("second", Run(review(item()), [Usage("m", 0.5, 3, 1.0, "none")])))
    assert (folder / "transcript.jsonl").read_text() == "second"
    assert not (folder / "failed-transcript.jsonl").exists()


def test_a_finished_run_keeps_the_artifacts_its_attempt_made_and_a_failed_attempt_keeps_none(tmp_path):
    store = make_store(tmp_path)
    case = make_case(tmp_path)
    folder = store.root / "runs" / "v" / "synthetic" / "rep0" / "round0"

    def review_fn(failure):
        async def fn(request, variant, policy, work, transcript):
            (work / "artifacts").mkdir()
            (work / "artifacts" / "check.txt").write_text("ok")
            if failure:
                raise failure
            return Run(review(item()), [Usage("m", 0.5, 3, 1.0, "none")])
        return fn

    go(case, store, review_fn(NoReview("no answer")))
    assert not (folder / "artifacts").exists()

    go(case, store, review_fn(None))
    assert (folder / "artifacts" / "check.txt").read_text() == "ok"


def test_a_run_with_no_review_is_recorded_and_the_other_repeats_still_run(tmp_path):
    store = make_store(tmp_path)

    go(make_case(tmp_path), store, FakeReview([NoReview("no answer within 900 seconds")]), repeats=3)

    assert len(list(store.failures())) == 1
    assert len(list(store.runs())) == 2


def test_a_resume_runs_only_the_slots_that_have_no_run(tmp_path):
    store, fake, case = make_store(tmp_path), FakeReview([NoReview("no answer")]), make_case(tmp_path)

    go(case, store, fake, repeats=3)
    assert fake.calls == 3
    assert len(list(store.runs())) == 2

    go(case, store, fake, repeats=3)

    assert fake.calls == 4
    assert len(list(store.runs())) == 3
    assert not list(store.failures())


def test_a_rate_limit_with_no_reset_time_is_raised():
    async def limited():
        raise RateLimited(None)

    with pytest.raises(RateLimited):
        asyncio.run(wait_out_rate_limits(limited, FakeClock(), lambda _: None))


def test_rate_limit_sleeps_until_the_reset_then_saves_the_run(tmp_path):
    store, clock, fake = make_store(tmp_path), FakeClock(), FakeReview([RateLimited(1_500)])

    go(make_case(tmp_path), store, fake, clock=clock)

    assert clock.slept == [560.0]
    assert fake.calls == 2
    assert store.has_run(Slot("v", "synthetic", 0, 0))
