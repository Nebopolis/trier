import asyncio
import json
from pathlib import Path

import pytest
from builders import entry, item, review
from trier_review import coverage, judge
from trier_review.diff import parse
from trier_review.agent import Run, Usage
from trier_review.cases import Case, FindingClass, Grader, LedgerEntry, Replay, Settings
from trier_review.pull import PullRequest
from trier_review.runner import SubscriptionPolicy, SystemClock
from trier_review.score import entry_hits, score_all, table
from trier_review.store import CandidateMatches, RunMeta, Score, Slot, Store

KEY = "key"
USAGE = [Usage("m", 1.0, 10, 5.0, "none")]
HIT, STALE, FALSE, UNMATCHED = FindingClass.hit, FindingClass.stale, FindingClass.false, FindingClass.unmatched


def replay(name: str, *ledger: LedgerEntry) -> Case:
    source = Replay(Path("."), PullRequest(1, "t", "b"), "base", ("h0", "h1"))
    return Case(name, "ask", Settings((), 1, 1, ()), source, ledger)


REPLAY = replay("pr", entry("a", True, {0, 1}), entry("b", True, {0, 1}), entry("noise", False, {0}))
FIXED = replay("fixed", entry("old", True, {0}), entry("new", True, {1}))
SCAFFOLD = Case(
    "synthetic", "ask", Settings((), 1, 1, ()), None,
    (Grader("g1", "trace", 3.0, ""), Grader("g2", "trace", 1.0, "")),
)


@pytest.fixture(autouse=True)
def fixed_diff(monkeypatch):
    monkeypatch.setattr(coverage, "replay_diff", lambda root, replay, round: parse(DIFF))


def store_run(
    store: Store, slot: Slot, found: dict[str, tuple[str | None, FindingClass]], grades: dict[str, bool] | None = None,
    scored: bool = True, candidates: dict[str, tuple[str | None, FindingClass]] | None = None, pool: list[str] | None = None,
):
    run = Run(review(*(item(k) for k in found)), USAGE, None if pool is None else [item(k) for k in pool])
    store.save_run(slot, run, RunMeta(None, "t"), store.root / "none.jsonl", store.root / "none")
    if scored:
        matches = {f: entry for f, (entry, _) in found.items()}
        pooled = candidates and CandidateMatches(
            {f: e for f, (e, _) in candidates.items()}, {f: c for f, (_, c) in candidates.items()}, {}
        )
        store.save_score(slot, KEY, Score(grades or {}, matches, {f: c for f, (_, c) in found.items()}, {}, pooled))


def row(rows, round: int):
    return next(r for r in rows if r.round == round)


def score(store, case, key):
    asyncio.run(score_all(store, [case], key, SubscriptionPolicy(), SystemClock(), log=lambda _: None))


def test_a_second_score_with_the_same_key_judges_nothing_and_another_key_is_scored_apart(tmp_path, monkeypatch):
    calls = []

    async def grade(report, grader, policy):
        calls.append(grader.name)
        return judge.Verdict(reason="r", passed=True)

    monkeypatch.setattr(judge, "grade", grade)
    store = Store(tmp_path, "b")
    slot = Slot("v", "synthetic", 0, 0)
    store_run(store, slot, {}, scored=False)

    score(store, SCAFFOLD, "k1")
    score(store, SCAFFOLD, "k1")
    assert calls == ["g1", "g2"]
    assert store.load_score(slot, "k1").grades == {"g1": True, "g2": True}
    assert store.load_score(slot, "k2") is None

    score(store, SCAFFOLD, "k2")
    assert len(calls) == 4
    assert store.load_score(slot, "k2") is not None


def test_scoring_judges_up_to_jobs_runs_at_once(tmp_path, monkeypatch):
    running = peak = 0

    async def grade(report, grader, policy):
        nonlocal running, peak
        running += 1
        peak = max(peak, running)
        await asyncio.sleep(0)
        running -= 1
        return judge.Verdict(reason="r", passed=True)

    monkeypatch.setattr(judge, "grade", grade)
    store = Store(tmp_path, "b")
    slots = [Slot("v", "synthetic", repeat, 0) for repeat in range(3)]
    for slot in slots:
        store_run(store, slot, {}, scored=False)

    asyncio.run(score_all(store, [SCAFFOLD], "k1", SubscriptionPolicy(), SystemClock(), jobs=2, log=lambda _: None))
    assert peak == 2
    assert all(store.load_score(slot, "k1") is not None for slot in slots)


def test_find_pass_candidates_are_read_from_the_run_with_repeated_keys_suffixed_and_saved_beside_the_score(tmp_path, monkeypatch):
    asked = []

    async def match(review, entries, policy):
        asked.append([f.key for f in review.findings])
        return [judge.Match(finding=f.key, entry="a" if f.key == "x-2" else None, reason="r") for f in review.findings]

    monkeypatch.setattr(judge, "match", match)
    store = Store(tmp_path, "b")
    slot = Slot("v", "pr", 0, 0)
    store_run(store, slot, {"f1": ("a", HIT)}, scored=False, pool=["x", "y", "x", "x"])

    score(store, REPLAY, KEY)

    assert asked[1] == ["x", "y", "x-2", "x-3"]
    saved = store.load_score(slot, KEY).candidates
    assert saved.matches["x-2"] == "a"
    assert saved.classes["x-2"] is HIT
    assert saved.classes["y"] is UNMATCHED


def test_a_run_with_no_find_pass_has_no_candidate_scores(tmp_path, monkeypatch):
    async def match(review, entries, policy):
        return [judge.Match(finding=f.key, entry=None, reason="r") for f in review.findings]

    monkeypatch.setattr(judge, "match", match)
    store = Store(tmp_path, "b")
    slot = Slot("v", "pr", 0, 0)
    store_run(store, slot, {"f1": ("a", HIT)}, scored=False)

    score(store, REPLAY, KEY)

    assert store.load_score(slot, KEY).candidates is None
    assert [r.cand_recall for r in table(store, KEY, [REPLAY])] == [None]


def test_candidate_recall_exceeds_recall_when_the_verifier_drops_an_entry_the_candidates_hit(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "pr", 0, 0), {"f1": ("a", HIT)}, candidates={"c1": ("a", HIT), "c2": ("b", HIT)})
    store_run(store, Slot("v", "pr", 1, 0), {"f1": ("a", HIT)}, candidates={"c1": ("a", HIT), "c2": ("noise", FALSE)})

    (only,) = table(store, KEY, [REPLAY])
    hits = {e.entry: e for e in entry_hits(store, KEY, [REPLAY])}

    assert only.recall == 1 / 2
    assert only.cand_recall == (1.0 + 1 / 2) / 2
    assert only.cand_union == 1.0
    assert (hits["b"].hits, hits["b"].cand_hits, hits["b"].scored) == (0, 1, 2)


def test_replay_recall_late_and_stability(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "pr", 0, 0), {"f1": ("a", HIT), "f2": ("noise", FALSE), "f3": (None, UNMATCHED)})
    store_run(store, Slot("v", "pr", 0, 1), {"f1": ("a", HIT), "f4": ("b", HIT)})
    store_run(store, Slot("v", "pr", 1, 0), {"f1": ("a", HIT)})

    rows = table(store, KEY, [REPLAY])

    first, second = row(rows, 0), row(rows, 1)
    assert first.recall == (1 / 2 + 1 / 2) / 2
    assert first.noise == round((2 + 0) / 2)
    assert first.stability == 1 / 2
    assert second.recall == 1.0
    assert second.late == 1  # b was in round 0's ledger, and no earlier round of this chain matched it


def test_union_recall_exceeds_mean_recall_when_repeats_each_hit_a_different_entry(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "pr", 0, 0), {"f1": ("a", HIT)})
    store_run(store, Slot("v", "pr", 1, 0), {"f1": ("b", HIT)})

    (only,) = table(store, KEY, [REPLAY])

    assert only.recall == 1 / 2
    assert only.union_recall == 1.0
    assert (only.owed, only.items) == (2, 1.0)


def test_entries_never_hit_come_first_in_the_per_entry_view(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "pr", 0, 0), {"f1": ("b", HIT)})
    store_run(store, Slot("v", "pr", 1, 0), {"f1": ("b", HIT), "f2": ("a", HIT)})

    hits = [(e.entry, e.hits, e.scored) for e in entry_hits(store, KEY, [REPLAY])]

    assert hits == [("a", 1, 2), ("b", 2, 2)]


def test_a_known_limit_is_not_owed_by_recall_and_not_noise_when_raised(tmp_path):
    limit = entry("limit").model_copy(update={"section": "known_limit"})
    case = replay("limits", entry("owed"), limit)
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "limits", 0, 0), {"f1": ("owed", HIT)})
    store_run(store, Slot("v", "limits", 1, 0), {"f1": ("owed", HIT), "f2": ("limit", HIT)})

    (only,) = table(store, KEY, [case])

    assert only.recall == 1.0
    assert only.noise == 0


def test_a_finding_matched_to_an_entry_absent_this_round_is_stale_and_not_a_hit(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "fixed", 0, 1), {"f1": ("old", STALE), "f2": ("new", HIT)})

    (only,) = table(store, KEY, [FIXED])

    assert only.stale == 1
    assert only.recall == 1.0
    assert only.noise == 0


def test_an_unscored_run_is_counted_and_left_out_of_the_metrics(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "pr", 0, 0), {"f1": ("a", HIT)})
    store_run(store, Slot("v", "pr", 1, 0), {"f1": (None, UNMATCHED)}, scored=False)

    (only,) = table(store, KEY, [REPLAY])

    assert (only.runs, only.unscored) == (2, 1)
    assert only.recall == 1 / 2
    assert only.noise == 0
    assert only.stability is None


def test_a_failed_slot_with_no_run_is_counted_and_a_later_run_clears_it(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "pr", 0, 0), {"f1": ("a", HIT)})
    store.save_failure(Slot("v", "pr", 1, 0), "boom", tmp_path / "none.jsonl")
    store.save_failure(Slot("v", "pr", 2, 0), "boom", tmp_path / "none.jsonl")
    store_run(store, Slot("v", "pr", 2, 0), {"f1": ("a", HIT)})

    (only,) = table(store, KEY, [REPLAY])

    assert (only.runs, only.failed) == (2, 1)


def test_a_round_whose_every_run_failed_still_gets_a_row(tmp_path):
    store = Store(tmp_path, "b")
    store.save_failure(Slot("v", "pr", 0, 0), "boom", tmp_path / "none.jsonl")

    (only,) = table(store, KEY, [REPLAY])

    assert (only.runs, only.failed, only.recall, only.cost_usd) == (0, 1, None, None)


def test_scaffold_grade_is_the_weighted_share_and_stability_the_grader_overlap(tmp_path):
    store = Store(tmp_path, "b")
    store_run(store, Slot("v", "synthetic", 0, 0), {}, {"g1": True, "g2": False})
    store_run(store, Slot("v", "synthetic", 1, 0), {}, {"g1": True, "g2": True})

    (only,) = table(store, KEY, [SCAFFOLD])

    assert only.grade == (3 / 4 + 1.0) / 2
    assert only.stability == 1 / 2


DIFF = """diff --git a/a.py b/a.py
--- a/a.py
+++ b/a.py
@@ -0,0 +1,10 @@
""" + "+x\n" * 10 + """diff --git a/dir/b.py b/dir/b.py
--- a/dir/b.py
+++ b/dir/b.py
@@ -4 +5 @@
-old
+new
"""


def test_read_coverage_counts_changed_lines_and_files_that_a_read_covered(tmp_path):
    store = Store(tmp_path, "b")
    slot = Slot("v", "pr", 0, 0)
    store_run(store, slot, {}, scored=False)
    calls = [
        {"pass": "review", "tool": "Read", "input": {"file_path": "/work/x/repo/a.py", "offset": 4, "limit": 3}},
        {"pass": "review", "tool": "Bash", "input": {"command": "git diff"}},
        {"pass": "review", "tool": "Read", "input": {"file_path": "/work/x/repo/dir/other.py"}},
    ]
    (store.folder(slot) / "transcript.jsonl").write_text("".join(json.dumps(c) + "\n" for c in calls))

    (only,) = table(store, KEY, [REPLAY])

    assert only.read_lines == 3 / 11
    assert only.read_files == 1 / 2
