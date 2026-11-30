import asyncio

import pytest
from builders import entry, item, review

from trier_review import judge
from trier_review.agent import NoReview, Usage
from trier_review.judge import Match, Matches
from trier_review.runner import SubscriptionPolicy


def match_with(monkeypatch, *matches: Match) -> list[Match]:
    async def fake_ask(*args, **kwargs):
        return Matches(matches=list(matches)), Usage("m", 0.0, 1, 0.0, "none")

    monkeypatch.setattr(judge, "ask", fake_ask)
    return asyncio.run(judge.match(review(item("f1"), item("f2")), [entry("a")], SubscriptionPolicy()))


def test_one_match_per_finding_is_returned(monkeypatch):
    found = match_with(monkeypatch, Match(finding="f1", entry="a", reason="r"), Match(finding="f2", entry=None, reason="r"))

    assert [m.entry for m in found] == ["a", None]


@pytest.mark.parametrize("matches, problem", [
    ([Match(finding="f1", entry="a", reason="r")], "missing findings: f2"),
    ([Match(finding="f1", entry=None, reason="r"), Match(finding="f2", entry=None, reason="r"), Match(finding="f3", entry=None, reason="r")], "unknown findings: f3"),
    ([Match(finding="f1", entry=None, reason="r"), Match(finding="f1", entry=None, reason="r"), Match(finding="f2", entry=None, reason="r")], "findings matched twice: f1"),
    ([Match(finding="f1", entry="zzz", reason="r"), Match(finding="f2", entry=None, reason="r")], "unknown entries: zzz"),
])
def test_a_match_set_that_does_not_fit_the_review_and_ledger_is_a_judge_failure(monkeypatch, matches, problem):
    with pytest.raises(NoReview, match=problem):
        match_with(monkeypatch, *matches)
