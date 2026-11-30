"""Metrics from stored runs."""

import asyncio
from collections import Counter, defaultdict
from collections.abc import Callable
from dataclasses import dataclass
from functools import partial
from itertools import combinations
from statistics import mean

from . import coverage, judge, render
from .agent import Policy
from .cases import Case, FindingClass, Graders, Ledger, Replay
from .findings import Finding, Review, pooled
from .runner import Clock, until_first_failure, wait_out_rate_limits
from .store import CandidateMatches, Score, Slot, Store


@dataclass(frozen=True)
class Row:
    """The metrics of one variant on one case of a batch, for one round of a replay. Runs without a score count in `unscored` and in no metric."""

    batch: str
    variant: str
    case: str
    round: int
    runs: int
    unscored: int
    failed: int
    grade: float | None
    recall: float | None
    placement: float | None
    stale: float | None
    noise: int | None
    late: int | None
    stability: float | None
    owed: int | None
    items: float | None
    union_recall: float | None
    cand_recall: float | None
    cand_union: float | None
    read_lines: float | None
    read_files: float | None
    cost_usd: float | None
    turns: float | None


@dataclass(frozen=True)
class EntryHits:
    """How many scored repeats of one variant hit one owed ledger entry in one round, and how many of them had a find-pass candidate hit it (None when no repeat has candidates)."""

    variant: str
    case: str
    round: int
    entry: str
    hits: int
    scored: int
    cand_hits: int | None
    cand_scored: int | None


def _by_name(cases: list[Case]) -> dict[str, Case]:
    return {c.name: c for c in cases}


async def score_all(
    store: Store, cases: list[Case], key: str, policy: Policy, clock: Clock, jobs: int = 1,
    log: Callable[[str], None] = print,
) -> None:
    """Judge each run of the batch that has no score for the answer key `key`, whose cases are `cases`, up to `jobs` runs at a time."""
    known = _by_name(cases)
    gate = asyncio.Semaphore(jobs)

    async def gated(slot: Slot, case: Case) -> None:
        async with gate:
            await _score_one(store, slot, case, key, policy, clock, log)

    unscored = [(s, known[s.case]) for s in store.runs() if s.case in known and store.load_score(s, key) is None]
    await until_first_failure(gated(slot, case) for slot, case in unscored)


async def _score_one(
    store: Store, slot: Slot, case: Case, key: str, policy: Policy, clock: Clock, log: Callable[[str], None]
) -> None:
    run = store.load_run(slot)
    review = run.review
    if isinstance(case.source, Replay):
        entries = list(case.key)

        async def judged(review: Review) -> CandidateMatches:
            found = await wait_out_rate_limits(partial(judge.match, review, entries, policy), clock, log)
            by_key = {e.key: e for e in entries}
            matches = {m.finding: m.entry for m in found}
            classes = {
                finding: FindingClass.unmatched if key is None else by_key[key].class_at(slot.round)
                for finding, key in matches.items()
            }
            return CandidateMatches(matches, classes, {m.finding: m.reason for m in found})

        final = await judged(review)
        pool = run.candidates
        candidates = None if pool is None else await judged(pooled(pool)) if pool else CandidateMatches({}, {}, {})
        store.save_score(slot, key, Score({}, final.matches, final.classes, final.reasons, candidates))
    else:
        report = render.comment(review)
        verdicts = {}
        for grader in case.key:
            verdicts[grader.name] = await wait_out_rate_limits(
                partial(judge.grade, report, grader, policy), clock, log
            )
        grades = {name: v.passed for name, v in verdicts.items()}
        store.save_score(slot, key, Score(grades, {}, {}, {name: v.reason for name, v in verdicts.items()}))


def _jaccard(sets: list[set[str]]) -> float | None:
    pairs = list(combinations(sets, 2))
    if not pairs:
        return None
    return mean(len(a & b) / len(a | b) if a | b else 1.0 for a, b in pairs)


def _mean(values: list[float]) -> float | None:
    return mean(values) if values else None


def _hit_findings(score: Score) -> list[str]:
    return [f for f, c in score.classes.items() if c is FindingClass.hit]


def _hit_entries(store: Store, key: str, slot: Slot) -> set[str]:
    score = store.load_score(slot, key)
    return {score.matches[f] for f in _hit_findings(score)} if score else set()


def _candidate_hits(score: Score) -> set[str] | None:
    c = score.candidates
    return None if c is None else {c.matches[f] for f, k in c.classes.items() if k is FindingClass.hit}


def _owed(case: Case, n: int) -> set[str]:
    # Recall asks for the problems a review must report; a known limit is optional, so it is neither owed nor noise.
    return {e.key for e in case.key if e.real and n in e.present and e.section != "known_limit"}


def _replay_row(store: Store, key: str, case: Case, scored: list[tuple[Slot, Score]]) -> dict:
    ledger: Ledger = case.key
    entries = {e.key: e for e in ledger}
    n = scored[0][0].round
    owed = _owed(case, n)
    recalls, placements, stales, noises, lates, matched_sets, item_counts, union = [], [], [], [], [], [], [], set()
    for slot, score in scored:
        sections = {f.key: f.section for f in store.load_run(slot).review.findings}
        item_counts.append(sum(s == "action_item" for s in sections.values()))
        hits = _hit_findings(score)
        found = {score.matches[f] for f in hits}
        union |= found & owed
        matched_sets.append({k for k in score.matches.values() if k})
        if owed:
            recalls.append(len(found & owed) / len(owed))
        if hits:
            placements.append(sum(sections[f] == entries[score.matches[f]].section for f in hits) / len(hits))
        stales.append(sum(c is FindingClass.stale for c in score.classes.values()))
        noises.append(sum(c in (FindingClass.false, FindingClass.unmatched) for c in score.classes.values()))
        earlier = set().union(*(_hit_entries(store, key, Slot(slot.variant, slot.case, slot.repeat, m)) for m in range(n)))
        lates.append(sum(1 for k in found & owed if any(m < n for m in entries[k].present) and k not in earlier))
    pooled = [h & owed for _, score in scored if (h := _candidate_hits(score)) is not None]
    return {
        "cand_recall": _mean([len(h) / len(owed) for h in pooled]) if owed else None,
        "cand_union": len(set().union(*pooled)) / len(owed) if pooled and owed else None,
        "recall": _mean(recalls), "placement": _mean(placements), "stale": _mean(stales),
        "noise": round(mean(noises)), "late": round(mean(lates)), "stability": _jaccard(matched_sets),
        "owed": len(owed), "items": mean(item_counts), "union_recall": len(union) / len(owed) if owed else None,
    }


def _scaffold_row(case: Case, scored: list[tuple[Slot, Score]]) -> dict:
    graders: Graders = case.key
    total = sum(g.weight for g in graders)
    weights = {g.name: g.weight for g in graders}
    passed = [{name for name, ok in score.grades.items() if ok} for _, score in scored]
    grade = mean(sum(weights[n] for n in names if n in weights) / total for names in passed)
    return {"grade": grade, "stability": _jaccard(passed)}


def _groups(store: Store, known: dict[str, Case]) -> dict[tuple[str, str, int], list[Slot]]:
    groups: dict[tuple[str, str, int], list[Slot]] = defaultdict(list)
    for slot in store.runs():
        if slot.case in known:
            groups[(slot.variant, slot.case, slot.round)].append(slot)
    return groups


def entry_hits(store: Store, key: str, cases: list[Case]) -> list[EntryHits]:
    """One per variant, replay case, round and owed entry, with the entries hit least often first."""
    known = _by_name(cases)
    found = []
    for (variant, name, round), slots in sorted(_groups(store, known).items()):
        case = known[name]
        scored = [s for s in slots if store.load_score(s, key)]
        if not isinstance(case.source, Replay) or not scored:
            continue
        hit_sets = [_hit_entries(store, key, s) for s in scored]
        cand_sets = [h for s in scored if (h := _candidate_hits(store.load_score(s, key))) is not None]
        found += [
            EntryHits(
                variant, name, round, e.key, sum(e.key in h for h in hit_sets), len(scored),
                sum(e.key in h for h in cand_sets) if cand_sets else None, len(cand_sets) if cand_sets else None,
            )
            for e in case.key if e.key in _owed(case, round)
        ]
    return sorted(found, key=lambda e: e.hits / e.scored)


def _read_row(store: Store, case: Case, round: int, slots: list[Slot]) -> dict:
    """Read coverage needs no judge, so it averages over every run of the round."""
    if not isinstance(case.source, Replay) or not slots:
        return {}
    changed = coverage.replay_diff(store.results / "diffs", case.source, round)
    found = [c for s in slots if (c := coverage.read_coverage(changed, store.load_transcript(s)))]
    return {"read_lines": _mean([c.lines for c in found]), "read_files": _mean([c.files for c in found])}


def table(store: Store, key: str, cases: list[Case]) -> list[Row]:
    """One row per variant and case, and per round for a replay, scored by the answer key `key`."""
    known = _by_name(cases)
    failed = Counter((s.variant, s.case, s.round) for s in store.failures())
    groups = _groups(store, known)
    for group in failed:
        if group[1] in known:
            groups.setdefault(group, [])
    rows = []
    for (variant, name, round), slots in sorted(groups.items()):
        case = known[name]
        scored = [(s, score) for s in slots if (score := store.load_score(s, key))]
        metrics = _read_row(store, case, round, slots)
        if scored:
            metrics |= _replay_row(store, key, case, scored) if isinstance(case.source, Replay) else _scaffold_row(case, scored)
        runs = [store.load_run(s) for s in slots]
        rows.append(Row(
            store.id, variant, name, round, len(slots), len(slots) - len(scored),
            failed[(variant, name, round)], metrics.get("grade"), metrics.get("recall"), metrics.get("placement"), metrics.get("stale"),
            metrics.get("noise"), metrics.get("late"), metrics.get("stability"),
            metrics.get("owed"), metrics.get("items"), metrics.get("union_recall"),
            metrics.get("cand_recall"), metrics.get("cand_union"),
            metrics.get("read_lines"), metrics.get("read_files"),
            _mean([sum(u.cost_usd for u in r.usage) for r in runs]), _mean([sum(u.turns for u in r.usage) for r in runs]),
        ))
    return rows


def unlabeled(store: Store, key: str, cases: list[Case]) -> dict[str, list[Finding]]:
    """The findings of replay cases that the judge matched to no ledger entry, once per key."""
    known = _by_name(cases)
    found: dict[str, dict[str, Finding]] = defaultdict(dict)
    for slot in store.runs():
        case = known.get(slot.case)
        if case is None or not isinstance(case.source, Replay) or (score := store.load_score(slot, key)) is None:
            continue
        for finding in store.load_run(slot).review.findings:
            if score.classes[finding.key] is FindingClass.unmatched:
                found[slot.case].setdefault(finding.key, finding)
    return {case: list(findings.values()) for case, findings in found.items()}
