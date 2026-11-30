import asyncio
import dataclasses
import json
import shutil
from pathlib import Path

import pytest
import yaml
from builders import item, review, site, there
from trier_review import agent, pipeline
from trier_review.agent import Failures, NoReview, Request, Run, Usage, Variant
from trier_review.batches import load_variants
from trier_review.ci import ci_variant
from trier_review.findings import Review
from trier_review.pipeline import (
    Bar, BatchRulings, Candidates, FindPass, JudgePass, Keys, KeyedRuling, OwnerRuling, PipelineVariant,
    PlanPass, PoolPass, Ruling, StoredPass, VerifyPass, WinnowPass, _Passes, decided, load_filter, load_focuses,
    majority_upholds, mapped_only, owner_rulings, parse_passes, placed, with_follow_ups,
)
from trier_review.runner import SubscriptionPolicy, run
from trier_review.store import RunMeta, Slot, Store
from trier_review.tools import Hunk, HunkQueue

from claude_agent_sdk import ResultMessage
from test_runner import FakeClock, make_case


REPO = Path(__file__).parents[2]


def with_guidance(plugin: Path) -> Path:
    """Copy the skill's finders.md and filter.md into a test plugin."""
    target = plugin / pipeline.REFERENCES
    target.mkdir(parents=True, exist_ok=True)
    for name in ("finders.md", "filter.md"):
        shutil.copy(REPO / pipeline.REFERENCES / name, target / name)
    return plugin


def result(is_error: bool = False) -> ResultMessage:
    return ResultMessage("success", 1, 1, is_error, 1, "s")


class FakeClient:
    """Answers each query with one result, and closes the hunks a script says."""

    def __init__(self, queue: HunkQueue, closing: list[int]):
        self.queue, self.closing, self.sent, self.disconnected = queue, closing, [], False

    async def connect(self) -> None: ...

    async def query(self, text: str) -> None:
        self.sent.append(text)

    async def receive_response(self):
        for hunk in self.queue.unrecorded()[: self.closing[len(self.sent) - 1]]:
            self.queue.record(hunk.id, "nothing", [])
        yield result()

    async def disconnect(self) -> None:
        self.disconnected = True


def follow_ups(hunk_count: int, closing: list[int]) -> tuple[FakeClient, list]:
    queue = HunkQueue([Hunk(str(i), "a.py", 1, 1, "") for i in range(hunk_count)])
    queue.next()
    client = FakeClient(queue, closing)

    async def collect():
        return [m async for m in with_follow_ups(queue, lambda options: client)("go", None)]

    return client, asyncio.run(collect())


def test_a_follow_up_goes_out_while_hunks_are_unrecorded_and_stops_after_two():
    client, messages = follow_ups(3, [0, 0, 0, 0])

    assert len(client.sent) == 3
    assert len(messages) == 3
    assert "3 hunks are not recorded" in client.sent[1]
    assert client.disconnected


def test_no_follow_up_goes_out_when_every_hunk_is_recorded():
    client, _ = follow_ups(2, [2])

    assert client.sent == ["go"]


def test_one_follow_up_goes_out_when_the_first_answer_leaves_a_hunk_unrecorded():
    client, _ = follow_ups(2, [1, 1])

    assert len(client.sent) == 2


def test_the_mapped_hook_refuses_a_read_outside_the_mapped_set_and_allows_one_inside(tmp_path):
    check = mapped_only(tmp_path, frozenset({"a.py"}), (tmp_path / "inputs",))

    def call(tool: str, **args):
        return asyncio.run(check({"tool_name": tool, "tool_input": args}, None, None))

    assert call("Read", file_path=str(tmp_path / "a.py")) == {}
    assert call("Read", file_path=str(tmp_path / "inputs" / "context.json")) == {}
    assert call("Read", file_path=str(tmp_path / "b.py"))["hookSpecificOutput"]["permissionDecision"] == "deny"
    assert call("Grep", pattern="x")["hookSpecificOutput"]["permissionDecision"] == "deny"


def _load(tmp_path, passes):
    return load_variants([{"name": "v", "model": "m", "passes": passes}], tmp_path)


def test_load_variants_rejects_a_chain_that_does_not_end_in_verify_or_that_is_blind_without_a_map(tmp_path):
    find = {"kind": "find", "model": "m"}
    verify = {"kind": "verify", "model": "m"}

    with pytest.raises(ValueError, match="verify"):
        _load(tmp_path, [verify, find])
    with pytest.raises(ValueError, match="map"):
        _load(tmp_path, [{**find, "visibility": "mapped"}, verify])


def test_load_variants_reads_a_valid_chain_with_defaults(tmp_path):
    [variant] = _load(tmp_path, [{"kind": "find", "model": "m", "tools": ["hunks"]}, {"kind": "verify", "model": "m"}])

    assert isinstance(variant, PipelineVariant)
    assert variant.passes[0].split == "whole"
    assert variant.plugin == tmp_path


def test_a_pipeline_run_returns_its_candidates_and_the_store_saves_them_with_the_run(tmp_path, monkeypatch):
    found = [item("c1"), item("c2")]

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        return (review(item("f1")) if model is Review else Candidates(findings=found)), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    plugin = tmp_path / "plugin"
    (plugin / ".claude-plugin").mkdir(parents=True)
    (plugin / "skills").mkdir()
    variant = PipelineVariant("v", "m", None, None, plugin, parse_passes("v", [
        {"kind": "find", "model": "m", "tools": ["references"]}, {"kind": "verify", "model": "m"},
    ]))
    request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1)

    done = asyncio.run(pipeline.review(request, variant, None, tmp_path / "work", tmp_path / "t", tmp_path))
    store, slot = Store(tmp_path / "out", "b"), Slot("v", "synthetic", 0, 0)
    store.save_run(slot, done, RunMeta(None, "t"), tmp_path / "t", tmp_path / "no-artifacts")

    assert [f.key for f in store.load_run(slot).candidates] == ["c1", "c2"]


def test_runner_calls_the_pipeline_for_a_variant_with_passes_and_the_agent_otherwise(tmp_path):
    calls: list[str] = []

    def fake(name):
        async def fn(request, variant, policy, work, transcript, code=None):
            calls.append(name if code is None else f"{name} {code}")
            return Run(review(item()), [Usage("m", 0.5, 3, 1.0, "none")])

        return fn

    variants = [Variant("plain", "m", None, None, tmp_path), PipelineVariant("piped", "m", None, None, tmp_path, ())]
    store = Store(tmp_path / "out", "b")

    asyncio.run(run(
        [make_case(tmp_path)], variants, 1, store, SubscriptionPolicy(), FakeClock(), 1,
        review_fn=fake("agent"), pipeline_fn=fake("pipeline"), log=lambda _: None,
    ))

    assert sorted(calls) == ["agent", f"pipeline {store.code}"]
    assert store.has_run(Slot("piped", "synthetic", 0, 0))


def _passes(tmp_path, monkeypatch, prior):
    """A pass runner whose ask records each prompt and options and answers with an empty result."""
    asked: list[tuple[str, object]] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        asked.append((prompt, options))
        return (review() if model is Review else Candidates(findings=[])), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    request = Request(tmp_path, None, "ask", prior, ("Read", "Grep", "Glob", "Bash(git diff:*)"), 1, 1)
    inputs = tmp_path / "inputs"
    inputs.mkdir()
    passes = _Passes(request, PipelineVariant("v", "m", None, None, tmp_path, ()), None, tmp_path, inputs, tmp_path / "t", "")
    passes.focuses, passes.guidance = load_focuses(REPO), load_filter(REPO)
    return passes, asked


def _find(visibility):
    return FindPass("m", None, "whole", "forward", visibility, "none", ("hunks", "references", "complexity"))


def test_a_focus_pass_prompt_holds_the_focus_text_of_finders_md_and_one_without_a_focus_holds_none(tmp_path, monkeypatch):
    passes, asked = _passes(tmp_path, monkeypatch, None)
    focuses = load_focuses(REPO)

    asyncio.run(passes.find(dataclasses.replace(_find("full"), focus="state"), 1))
    asyncio.run(passes.find(_find("full"), 2))

    assert focuses["state"].startswith("Find missing/absent state defaulted to pass, fail, zero, or empty")
    assert focuses["state"] in asked[0][0]
    assert all("one finder of a fan-out" in prompt and "launch no subagents" in prompt for prompt, _ in asked)
    assert not any(paragraph in asked[1][0] for paragraph in focuses.values())


def test_every_focus_the_ci_variant_names_is_a_section_of_finders_md_and_a_missing_one_fails_before_any_call(tmp_path, monkeypatch):
    focuses = load_focuses(REPO)
    named = {v.name: v for v in load_variants(yaml.safe_load((REPO / "review" / "variants.yaml").read_text()), REPO)}
    used = {p.focus for v in named.values() if isinstance(v, PipelineVariant) for p in v.passes if isinstance(p, FindPass) and p.focus}
    assert {"requirements", "producers", "touched", "absence"} <= used <= focuses.keys()
    assert all(text and "\n" not in text for text in focuses.values())
    raw = [{"kind": "find", "model": "m", "focus": "luck"}, {"kind": "pool"}]
    with pytest.raises(ValueError, match="variant v: focus 'luck'"):
        load_variants([{"name": "v", "model": "m", "passes": raw}], with_guidance(tmp_path / "plugin"))
    asked: list[str] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        asked.append(label)
        return Candidates(findings=[]), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1)
    raw = [{"kind": "find", "model": "m", "focus": "state"}, {"kind": "pool"}]

    bare = _pipeline_variant(tmp_path / "b", raw)
    (bare.plugin / pipeline.REFERENCES / "finders.md").unlink()
    with pytest.raises(ValueError, match="finders.md, which is missing"):
        asyncio.run(pipeline.review(request, bare, None, tmp_path / "wb", tmp_path / "t", tmp_path))
    assert asked == []


def test_the_filter_guidance_of_filter_md_is_in_every_examples_prompt_and_a_missing_file_fails_before_any_call(tmp_path, monkeypatch):
    guidance = load_filter(REPO)
    passes, seen = _winnowing(tmp_path, monkeypatch, {"a": _bar()}, [])
    passes.guidance, passes.rulings = guidance, "RULINGS"
    prompts: list[str] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        prompts.append(prompt)
        used = Usage("m", 0, 1, 0, "none")
        return (review(), used) if model is Review else (_owner(), used)

    monkeypatch.setattr(agent, "ask", fake_ask)
    asyncio.run(passes.winnow(WinnowPass("m", None, 1, ask="examples")))

    assert "`verdict`: `action_item` when the owner would want it fixed" in guidance
    assert guidance in prompts[0] and prompts[0].index(guidance) < prompts[0].index("RULINGS") < prompts[0].index("The candidate:")
    with pytest.raises(ValueError, match="filter.md, which is missing"):
        load_filter(tmp_path / "empty")
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1)
    variant = _pipeline_variant(tmp_path / "c", [{"kind": "find", "model": "m"}, {"kind": "winnow", "model": "m", "ask": "examples"}])
    (variant.plugin / pipeline.REFERENCES / "filter.md").unlink()
    prompts.clear()
    with pytest.raises(ValueError, match="filter.md, which is missing"):
        asyncio.run(pipeline.review(request, variant, None, tmp_path / "wc", tmp_path / "t", tmp_path))
    assert prompts == []


def test_the_verify_prompt_names_prior_json_only_when_there_is_a_prior(tmp_path, monkeypatch):
    for prior, named in ((review(item()), True), (None, False)):
        directory = tmp_path / str(named)
        directory.mkdir()
        passes, asked = _passes(directory, monkeypatch, prior)

        asyncio.run(passes.verify(VerifyPass("m", None)))

        assert ("prior.json" in asked[0][0]) is named


def test_a_mapped_find_pass_has_no_bash_and_no_references_or_complexity_tool(tmp_path, monkeypatch):
    passes, asked = _passes(tmp_path, monkeypatch, None)

    asyncio.run(passes.find(_find("mapped"), 1))
    asyncio.run(passes.find(_find("full"), 2))

    blind, full = asked[0][1].allowed_tools, asked[1][1].allowed_tools
    assert not any(t.startswith("Bash") for t in blind)
    assert not any(t.endswith(("references", "complexity")) for t in blind)
    assert {"Read", "Grep", "Glob", "mcp__trier__next_hunk", "mcp__trier__record_hunk"} <= set(blind)
    assert "mcp__trier__references" in full and "Bash(git diff:*)" in full


def test_a_pipeline_variant_takes_neither_plugins_nor_tools(tmp_path):
    passes = [{"kind": "find", "model": "m"}, {"kind": "pool"}]
    for key, value in (("plugins", ["~/x"]), ("tools", ["Write"])):
        with pytest.raises(ValueError, match=key):
            load_variants([{"name": "v", "model": "m", key: value, "passes": passes}], tmp_path)


def _ruling(holds=True, at_base=False, normal_run_hits=False, rule=None, trivia=False) -> Ruling:
    return Ruling(holds=holds, at_base=at_base, normal_run_hits=normal_run_hits, rule=rule, trivia=trivia, reason="r")


def test_a_ruling_puts_a_candidate_in_one_section_or_drops_it():
    assert _ruling(holds=False, normal_run_hits=True).section() is None
    assert _ruling(trivia=True, normal_run_hits=True).section() is None
    assert _ruling(at_base=True, normal_run_hits=True).section() == "already_there"
    assert _ruling(normal_run_hits=True).section() == "action_item"
    assert _ruling(rule="Errors").section() == "action_item"
    assert _ruling().section() == "known_limit"


def test_a_candidate_keeps_its_title_sites_and_text_when_its_section_changes():
    moved = placed(item("a", sites=[site("x.py", 7)]), "known_limit")

    assert (moved.section, moved.key, moved.title, moved.sites, moved.case) == (
        "known_limit", "a", "Title of a", [site("x.py", 7)], "It breaks.",
    )
    assert placed(there(), "already_there") == there()


def _judging(tmp_path, monkeypatch, rulings):
    """A pass runner whose judge calls answer by the candidate's key and whose merge call records the kept keys."""
    passes, _ = _passes(tmp_path, monkeypatch, None)
    merged: list[list[str]] = []
    running = [0, 0]

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        if model is Review:
            kept = Candidates.model_validate_json((passes.inputs / "kept.json").read_text())
            merged.append([f.key for f in kept.findings])
            return review(), Usage("m", 0, 1, 0, "none")
        running[0] += 1
        running[1] = max(running)
        for _ in range(3):
            await asyncio.sleep(0)
        running[0] -= 1
        return rulings[next(k for k in rulings if f'"key": "{k}"' in prompt)], Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    return passes, merged, running


def test_a_dropped_candidate_never_reaches_the_merge_call_and_the_kept_ones_carry_their_ruled_section(tmp_path, monkeypatch):
    rulings = {"real": _ruling(normal_run_hits=True), "false": _ruling(holds=False), "old": _ruling(at_base=True), "edge": _ruling()}
    passes, merged, _ = _judging(tmp_path, monkeypatch, rulings)
    passes.pool = [item(k) for k in rulings]

    asyncio.run(passes.judge(JudgePass("m", None)))

    kept = Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings
    assert merged == [["real", "old", "edge"]]
    assert [f.section for f in kept] == ["action_item", "already_there", "known_limit"]


def test_judge_calls_run_at_most_jobs_at_once(tmp_path, monkeypatch):
    rulings = {f"c{i}": _ruling() for i in range(5)}
    passes, _, running = _judging(tmp_path, monkeypatch, rulings)
    passes.pool = [item(k) for k in rulings]

    asyncio.run(passes.judge(JudgePass("m", None, jobs=2)))

    assert running[1] == 2


def test_parallel_find_passes_overlap_and_a_seeded_pass_waits_for_them(tmp_path, monkeypatch):
    events: list[str] = []
    running = [0, 0]

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        if model is Review:
            return review(), Usage("m", 0, 1, 0, "none")
        events.append(f"start {label}")
        running[0] += 1
        running[1] = max(running)
        for _ in range(5 if label == "find-1" else 1):
            await asyncio.sleep(0)
        running[0] -= 1
        events.append(f"end {label}")
        return Candidates(findings=[item(label)]), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    plugin = tmp_path / "plugin"
    (plugin / ".claude-plugin").mkdir(parents=True)
    (plugin / "skills").mkdir()
    find = {"kind": "find", "model": "m", "tools": ["references"]}
    raw = [find, find, {**find, "seed": "previous"}, {"kind": "verify", "model": "m"}]
    variant = PipelineVariant("v", "m", None, None, plugin, parse_passes("v", raw, True), parallel=True)

    done = asyncio.run(pipeline.review(Request(tmp_path, None, "ask", None, ("Read",), 1, 1), variant, None, tmp_path / "work", tmp_path / "t", tmp_path))

    assert running[1] == 2
    assert events[:2] == ["start find-1", "start find-2"]
    assert events[2:] == ["end find-2", "end find-1", "start find-3", "end find-3"]
    assert [f.key for f in done.candidates] == ["find-1", "find-2", "find-3"]


def test_ci_plans_with_sonnet_and_falls_back_to_five_parallel_finds_and_an_examples_winnow(tmp_path):
    ci = ci_variant(Path(__file__).parents[2])

    assert [type(p) for p in ci.passes] == [PlanPass] and ci.passes[0].model == "claude-sonnet-5-5"
    assert ci.parallel
    assert [type(p) for p in ci.fallback] == [FindPass] * 5 + [WinnowPass]
    assert ci.fallback[-1].ask == "examples"


def test_the_new_variants_load_and_parallel_needs_two_find_passes(tmp_path):
    defs = yaml.safe_load((Path(__file__).parents[1] / "variants.yaml").read_text())
    named = {v.name: v for v in load_variants(defs, REPO)}

    assert isinstance(named["opus-queue-judged"].passes[-1], JudgePass)
    assert named["sonnet-questions-absence-verify"].parallel and named["pooled-judged"].parallel
    assert named["sonnet-questions-absence-verify"].passes[4].focus == "absence"
    with pytest.raises(ValueError, match="parallel"):
        parse_passes("v", [{"kind": "find", "model": "m"}, {"kind": "judge", "model": "m"}], True)


def _pipeline_variant(tmp_path, raw):
    plugin = tmp_path / "plugin"
    (plugin / ".claude-plugin").mkdir(parents=True, exist_ok=True)
    (plugin / "skills").mkdir(exist_ok=True)
    with_guidance(plugin)
    return PipelineVariant("v", "m", None, None, plugin, parse_passes("v", raw))


def _change(path: str, line: str) -> str:
    return f"diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+{line}\n"


def test_a_pass_whose_when_fails_makes_no_call_and_writes_its_skipped_line(tmp_path, monkeypatch):
    passes, asked = _passes(tmp_path, monkeypatch, None)
    docs_pass = dataclasses.replace(_find("full"), when="docs")
    code_pass = dataclasses.replace(_find("full"), when="code")

    passes.diff = _change("a.py", "x = 1")
    asyncio.run(passes.find(docs_pass, 1))
    asyncio.run(passes.find(code_pass, 2))
    passes.diff = _change("README.md", "text")
    asyncio.run(passes.find(code_pass, 3))
    asyncio.run(passes.find(docs_pass, 4))
    passes.diff = _change("a.py", "# a note")
    asyncio.run(passes.find(docs_pass, 5))

    assert len(asked) == 3
    lines = [json.loads(line) for line in (tmp_path / "t").read_text().splitlines()]
    assert [line for line in lines if "skipped" in line] == [
        {"pass": "find-1", "skipped": "docs"},
        {"pass": "find-3", "skipped": "code"},
    ]


def test_the_failures_tests_and_docs_focuses_and_the_plus_variant_load(tmp_path):
    for focus in ("failures", "tests", "docs"):
        [find, _] = parse_passes("v", [{"kind": "find", "model": "m", "focus": focus, "when": "code"}, {"kind": "pool"}])

        assert find.focus == focus and find.when == "code"
    with pytest.raises(ValueError, match="variant v: when 'never'"):
        parse_passes("v", [{"kind": "find", "model": "m", "when": "never"}, {"kind": "pool"}])
    defs = yaml.safe_load((Path(__file__).parents[1] / "variants.yaml").read_text())
    named = {v.name: v for v in load_variants(defs, REPO)}
    assert [p.when for p in named["max-recall-plus"].passes[:-1]] == ["always"] * 4 + ["code"] * 3 + ["docs"]
    assert all(p.when == "always" for p in named["max-recall"].passes[:-1])


def test_the_requirements_producers_and_touched_focuses_are_accepted():
    for focus in ("requirements", "producers", "touched"):
        [find, _] = parse_passes("v", [{"kind": "find", "model": "m", "focus": focus}, {"kind": "pool"}])

        assert find.focus == focus


def test_a_pool_pass_returns_every_candidate_unchanged_with_no_review_call(tmp_path, monkeypatch):
    found = [item("c1"), item("c2")]
    asked: list[type] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        asked.append(model)
        return Candidates(findings=found), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    variant = _pipeline_variant(tmp_path, [{"kind": "find", "model": "m", "tools": ["references"]}, {"kind": "pool"}])
    request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1)

    done = asyncio.run(pipeline.review(request, variant, None, tmp_path / "work", tmp_path / "t", tmp_path))

    assert asked == [Candidates]
    assert done.review.findings == found


def test_a_stored_pass_loads_the_same_slots_candidates_and_a_missing_slot_fails_with_no_review(tmp_path, monkeypatch):
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    results = tmp_path / "results"
    source, target = Store(results, "old"), Store(results, "new")
    meta = RunMeta(None, "t")
    source.save_run(Slot("src", "case", 0, 1), Run(review(item("r1")), [], [item("c1"), item("c2")]), meta, tmp_path / "t", tmp_path / "x")
    source.save_run(Slot("pooled", "case", 0, 1), Run(review(item("p1")), []), meta, tmp_path / "t", tmp_path / "x")
    source.save_run(Slot("src", "case", 0, 0), Run(review(item("other")), [], [item("other")]), meta, tmp_path / "t", tmp_path / "x")

    def start(variant_name, slot, only=None):
        raw = [{"kind": "stored", "batch": "old", "variant": variant_name, "keys": only}, {"kind": "pool"}]
        request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1, slot)
        work = target.root / ".work" / f"{variant_name}{slot.repeat}{slot.round}{only is not None}"
        return asyncio.run(pipeline.review(request, _pipeline_variant(tmp_path, raw), None, work, tmp_path / "t", target.code))

    keys = lambda done: [f.key for f in done.review.findings]
    assert keys(start("src", Slot("new", "case", 0, 1))) == ["c1", "c2"]
    assert keys(start("src", Slot("new", "case", 0, 1), ["c2", "elsewhere"])) == ["c2"]
    assert keys(start("pooled", Slot("new", "case", 0, 1))) == ["p1"]
    with pytest.raises(NoReview):
        start("src", Slot("new", "case", 1, 1))


def _bar(holds=True, stated_in_pr=False, hit=True, loud=False, kind="defect", rule=None) -> Bar:
    return Bar(
        holds=holds, kind=kind, stated_caveat=stated_in_pr, hit_in_use=hit, loud_and_quick_to_fix=loud, rule=rule,
        reason="r",
    )


def test_a_candidate_stands_only_when_a_majority_of_votes_uphold_it():
    assert majority_upholds([_bar(), _bar(), _bar(holds=False)])
    assert not majority_upholds([_bar(), _bar(holds=False), _bar(holds=False)])
    assert not majority_upholds([_bar(loud=True)] * 2 + [_bar()])
    assert not majority_upholds([_bar(hit=False)] * 2 + [_bar()])
    assert not majority_upholds([_bar(stated_in_pr=True)] * 2 + [_bar()])
    assert not majority_upholds([_bar(), _bar(holds=False)])


def test_a_rule_stands_only_when_the_vote_names_the_rule_and_a_wrong_doc_stands_when_it_holds():
    assert _bar(kind="rule", rule="Each fact has one owner.").upholds()
    assert not _bar(kind="rule").upholds()
    assert _bar(kind="doc").upholds()
    assert not _bar(kind="doc", stated_in_pr=True).upholds()
    assert not _bar(kind="doc", holds=False).upholds()


def _winnowing(tmp_path, monkeypatch, bars, keep):
    """A pass runner whose votes answer by the candidate's key, whose gate returns `keep`, and whose merge records the kept keys."""
    passes, _ = _passes(tmp_path, monkeypatch, None)
    seen: dict[str, list[str]] = {"gate": [], "merge": []}

    def kept_keys():
        return [f.key for f in Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings]

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        used = Usage("m", 0, 1, 0, "none")
        if model is Keys:
            seen["gate"] = kept_keys()
            return Keys(keep=keep), used
        if model is Review:
            seen["merge"] = kept_keys()
            return review(), used
        return bars[next(k for k in bars if f'"key": "{k}"' in prompt)], used

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.pool = [item(k) for k in bars]
    return passes, seen


def test_dropped_candidates_never_reach_the_gate_and_the_kept_ones_keep_their_section(tmp_path, monkeypatch):
    bars = {"real": _bar(), "false": _bar(holds=False), "stated": _bar(stated_in_pr=True)}
    passes, seen = _winnowing(tmp_path, monkeypatch, bars, ["real", "false"])
    passes.pool[0] = placed(passes.pool[0], "known_limit")

    asyncio.run(passes.winnow(WinnowPass("m", None, gate="g")))

    kept = Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings
    assert seen == {"gate": ["real"], "merge": ["real"]}
    assert [f.section for f in kept] == ["known_limit"]


def test_the_gate_can_drop_a_kept_finding_but_cannot_add_one(tmp_path, monkeypatch):
    bars = {"a": _bar(), "b": _bar(), "c": _bar(holds=False)}
    passes, seen = _winnowing(tmp_path, monkeypatch, bars, ["b", "c", "ghost"])

    asyncio.run(passes.winnow(WinnowPass("m", None, gate="g")))

    assert seen == {"gate": ["a", "b"], "merge": ["b"]}


def test_a_winnow_without_a_gate_merges_what_the_votes_kept(tmp_path, monkeypatch):
    bars = {"a": _bar(), "b": _bar(loud=True)}
    passes, seen = _winnowing(tmp_path, monkeypatch, bars, [])

    asyncio.run(passes.winnow(WinnowPass("m", None)))

    assert seen == {"gate": [], "merge": ["a"]}


def test_the_pool_and_winnow_variants_load_and_the_order_rules_hold(tmp_path):
    defs = yaml.safe_load((Path(__file__).parents[1] / "variants.yaml").read_text())
    named = {v.name: v for v in load_variants(defs, REPO)}
    find = {"kind": "find", "model": "m"}

    assert isinstance(named["max-recall"].passes[-1], PoolPass) and named["max-recall"].parallel
    assert isinstance(named["winnow-sonnet"].passes[0], StoredPass)
    assert named["winnow-sonnet"].passes[1] == WinnowPass("claude-sonnet-5-5", None, 3, "claude-opus-5-5")
    assert parse_passes("v", [{"kind": "stored", "batch": "b", "variant": "x"}, {**find, "seed": "previous"}, {"kind": "pool"}])
    with pytest.raises(ValueError, match="pool"):
        parse_passes("v", [{"kind": "pool"}])
    with pytest.raises(ValueError, match="last"):
        parse_passes("v", [find, {"kind": "pool"}, find])
    with pytest.raises(ValueError, match="map"):
        parse_passes("v", [{**find, "visibility": "mapped"}, {"kind": "pool"}])


def _owner(holds=True, verdict="action_item") -> OwnerRuling:
    return OwnerRuling(holds=holds, verdict=verdict, like=None, reason="r")


def _code_tree(root: Path, cases: dict[str, str]) -> Path:
    """A batch code tree whose replay cases hold one ledger entry each, named by key."""
    for name, key in cases.items():
        folder = root / "evals" / "replays" / name
        folder.mkdir(parents=True)
        (folder / "case.yaml").write_text(f"name: {name}\nreplay:\n  pull: 1\n  title: t\n  body: b\n  base: x\n  heads: [h0]\n")
        (folder / "ledger.yaml").write_text(
            f"- key: {key}\n  title: Title of {key}\n  kind: defect\n  section: known_limit\n  real: false\n"
            f"  files: [a.py]\n  present: [0]\n  note: Note of {key}\n"
        )
    return root


def test_the_examples_leave_out_the_case_under_review_and_hold_the_others_rulings(tmp_path):
    code = _code_tree(tmp_path / "code", {"one": "key-one", "two": "key-two"})

    text = owner_rulings(code, "one")

    assert "key: key-two" in text and "key-one" not in text
    assert "pull request: t\nfiles: a.py\nkey: key-two\ntitle: Title of key-two\nkind: defect\nsection: known_limit\nreal: false\nnote: Note of key-two" in text
    assert "present" not in text


def test_ci_leaves_out_no_case_so_it_keeps_every_ruling(tmp_path):
    code = _code_tree(tmp_path / "code", {"one": "key-one", "two": "key-two"})

    text = owner_rulings(code, None)

    assert "key: key-one" in text and "key: key-two" in text


def test_an_examples_winnow_with_no_rulings_fails_before_any_call_and_a_run_with_no_slot_leaves_out_no_case(tmp_path, monkeypatch):
    asked: list[str] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        asked.append(label)
        return Candidates(findings=[]), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    raw = [{"kind": "find", "model": "m"}, {"kind": "winnow", "model": "m", "ask": "examples"}]
    attempts = iter("abc")

    def start(slot):
        work = tmp_path / "batch" / ".work" / next(attempts)
        request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1, slot)
        return asyncio.run(pipeline.review(request, _pipeline_variant(tmp_path, raw), None, work, tmp_path / "t", tmp_path / "batch" / "code"))

    with pytest.raises(ValueError, match="replay cases"):
        start(Slot("v", "one", 0, 0))
    _code_tree(tmp_path / "batch" / "code", {"one": "key-one"})
    with pytest.raises(ValueError, match="other than one"):
        start(Slot("v", "one", 0, 0))
    assert asked == []
    assert start(None).review.findings == []


def test_examples_votes_keep_what_holds_and_is_not_not_real_in_the_verdicts_section(tmp_path, monkeypatch):
    votes = {
        "act": _owner(), "limit": _owner(verdict="known_limit"), "no": _owner(verdict="not_real"),
        "false": _owner(holds=False),
    }
    passes, seen = _winnowing(tmp_path, monkeypatch, {k: _bar() for k in votes}, [])

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        used = Usage("m", 0, 1, 0, "none")
        if model is Review:
            seen["merge"] = [f"{f.key}:{f.section}" for f in Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings]
            return review(), used
        assert model is OwnerRuling
        seen.setdefault("prompts", []).append(prompt)
        return votes[next(k for k in votes if f'"key": "{k}"' in prompt)], used

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.rulings = "RULINGS"

    asyncio.run(passes.winnow(WinnowPass("m", None, 1, ask="examples")))

    assert seen["merge"] == ["act:action_item", "limit:known_limit"]
    assert all(p.index("RULINGS") < p.index("The candidate:") for p in seen["prompts"])


def test_the_majority_verdict_among_votes_that_hold_decides_and_a_tie_goes_to_the_less_severe():
    assert decided([_owner(), _owner(), _owner(verdict="not_real")]) == "action_item"
    assert decided([_owner(verdict="not_real"), _owner(verdict="not_real"), _owner()]) is None
    assert decided([_owner(), _owner(verdict="known_limit")]) == "known_limit"
    assert decided([_owner(), _owner(verdict="not_real")]) is None
    assert decided([_owner(), _owner(verdict="known_limit"), _owner(holds=False, verdict="not_real")]) == "known_limit"
    assert decided([_owner(holds=False)] * 3) is None
    assert decided([_owner(verdict="already_there")]) == "already_there"
    assert decided([_owner(), _owner(verdict="already_there")]) == "already_there"


def test_the_examples_variant_loads(tmp_path):
    defs = yaml.safe_load((Path(__file__).parents[1] / "variants.yaml").read_text())
    named = {v.name: v for v in load_variants(defs, REPO)}

    assert named["winnow-examples"].passes[1] == WinnowPass("claude-sonnet-5-5", None, 1, ask="examples")
    assert named["winnow-pools-kinds"].passes[1].ask == "bar"
    with pytest.raises(ValueError, match="ask"):
        parse_passes("v", [{"kind": "stored", "batch": "b", "variant": "x"}, {"kind": "winnow", "model": "m", "ask": "other"}])


def test_the_batched_variant_keeps_the_targeted_pool_and_rules_ten_candidates_a_call(tmp_path):
    defs = yaml.safe_load((Path(__file__).parents[1] / "variants.yaml").read_text())
    named = {v.name: v for v in load_variants(defs, REPO)}

    assert named["winnow-examples-batched"].passes[0] == named["winnow-examples-targeted"].passes[0]
    assert named["winnow-examples-batched"].passes[1] == WinnowPass("claude-sonnet-5-5", None, 1, ask="examples", batch=10)
    assert named["winnow-examples"].passes[1].batch == 1
    for bad in ({"batch": 0}, {"batch": 5, "ask": "bar"}):
        with pytest.raises(ValueError, match="batch"):
            parse_passes("v", [{"kind": "stored", "batch": "b", "variant": "x"}, {"kind": "winnow", "model": "m", **bad}])


def _batched(tmp_path, monkeypatch, keys, answer):
    """A batched examples winnow over candidates `keys`, which may repeat.

    Each batch call is answered by `answer(call number, [(id, key)] of the batch)`, with the ids and keys read from the prompt; an answer that raises NoReview is a failed call.
    """
    passes, _ = _passes(tmp_path, monkeypatch, None)
    passes.rulings = "RULINGS"
    calls: list[list[tuple[int, str]]] = []
    merged: list[str] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        used = Usage("m", 0, 1, 0, "none")
        if model is Review:
            merged[:] = [f"{f.key}:{f.section}" for f in Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings]
            return review(), used
        assert model is BatchRulings
        listing = prompt.split("The candidates:\n")[1].split("\n\nReturn one ruling")[0]
        asked = [(entry["id"], entry["candidate"]["key"]) for entry in json.loads(listing)]
        calls.append(asked)
        return BatchRulings(rulings=answer(len(calls), asked)), used

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.pool = [item(k) for k in keys]
    return passes, calls, merged


def _keyed(id, verdict="action_item", holds=True):
    return KeyedRuling(id=id, holds=holds, verdict=verdict, like=None, reason="r")


def _ballots(passes):
    """Each ruled candidate's verdicts, by position in the pool, from the winnow's transcript lines."""
    lines = [json.loads(line) for line in passes.transcript.read_text().splitlines()]
    return [[v["verdict"] for v in line["votes"]] for line in lines if line.get("pass") == "winnow" and "votes" in line]


def test_a_batched_winnow_makes_one_call_per_ten_candidates_and_places_each_by_its_own_verdict(tmp_path, monkeypatch):
    keys = [f"c{n:02}" for n in range(25)]
    verdicts = {"c00": "known_limit", "c03": "not_real", "c14": "already_there", "c24": "known_limit"}
    passes, calls, merged = _batched(
        tmp_path, monkeypatch, keys, lambda number, asked: [_keyed(i, verdicts.get(k, "action_item")) for i, k in asked]
    )

    asyncio.run(passes.winnow(WinnowPass("m", None, 1, ask="examples", batch=10)))

    assert [len(c) for c in calls] == [10, 10, 5]
    assert "c03:action_item" not in merged and not any(m.startswith("c03") for m in merged)
    assert [m for m in merged if m.split(":")[0] in verdicts] == ["c00:known_limit", "c14:already_there", "c24:known_limit"]
    assert len(merged) == 24
    assert passes.unruled == 0


def test_a_candidate_a_batch_answer_leaves_out_is_unruled_and_stays_in_its_own_section(tmp_path, monkeypatch):
    passes, calls, merged = _batched(
        tmp_path, monkeypatch, ["a", "b", "c"], lambda number, asked: [_keyed(i, "not_real") for i, k in asked if k != "b"]
    )

    asyncio.run(passes.winnow(WinnowPass("m", None, 1, ask="examples", batch=10)))

    assert len(calls) == 1
    assert merged == ["b:action_item"]
    assert passes.unruled == 1


def test_a_batched_winnow_whose_answers_rule_on_nothing_gives_no_review(tmp_path, monkeypatch):
    passes, _, _ = _batched(tmp_path, monkeypatch, ["a", "b"], lambda number, asked: [])

    with pytest.raises(NoReview, match="every winnow vote failed"):
        asyncio.run(passes.winnow(WinnowPass("m", None, 1, ask="examples", batch=10)))


def test_candidates_that_share_a_key_in_one_batch_are_placed_each_by_its_own_ruling_and_an_id_given_twice_rules_neither(tmp_path, monkeypatch):
    passes, _, merged = _batched(
        tmp_path, monkeypatch, ["same", "same", "other"],
        lambda number, asked: [_keyed(1, "known_limit"), _keyed(2, "action_item"), _keyed(3, "not_real")],
    )

    asyncio.run(passes.winnow(WinnowPass("m", None, 1, ask="examples", batch=10)))

    assert merged == ["same:known_limit", "same:action_item"]

    (tmp_path / "twice").mkdir()
    twice, _, merged = _batched(
        tmp_path / "twice", monkeypatch, ["same", "same"],
        lambda number, asked: [_keyed(1, "not_real"), _keyed(1, "action_item"), _keyed(2, "not_real")],
    )
    asyncio.run(twice.winnow(WinnowPass("m", None, 1, ask="examples", batch=10)))

    assert merged == ["same:action_item"]
    assert twice.unruled == 1


def test_batched_votes_land_on_their_own_candidates_and_a_failed_batch_call_costs_only_its_candidates_that_vote(tmp_path, monkeypatch):
    def answer(number, asked):
        if number == 4:
            raise NoReview("the call died")
        return [_keyed(i, "action_item" if i == 1 else "known_limit") for i, _ in asked]

    passes, calls, merged = _batched(tmp_path, monkeypatch, ["a", "b", "c", "d"], answer)

    asyncio.run(passes.winnow(WinnowPass("m", None, 2, ask="examples", batch=2)))

    assert [[k for _, k in c] for c in calls] == [["a", "b"], ["a", "b"], ["c", "d"], ["c", "d"]]
    assert _ballots(passes) == [["action_item"] * 2, ["known_limit"] * 2, ["action_item"], ["known_limit"]]
    assert merged == ["a:action_item", "b:known_limit", "c:action_item", "d:known_limit"]
    assert passes.unruled == 0


def _failing_finds(tmp_path, monkeypatch, failing):
    """A parallel run of three finds and a pool, where the finds named in `failing` end without an answer."""

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        if label in failing:
            raise NoReview(f"{label} died")
        return Candidates(findings=[item(label)]), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    find = {"kind": "find", "model": "m", "tools": ["references"]}
    variant = dataclasses.replace(_pipeline_variant(tmp_path, [find, find, find, {"kind": "pool"}]), parallel=True)
    transcript = tmp_path / "t"
    request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1)
    return lambda: asyncio.run(pipeline.review(request, variant, None, tmp_path / "work", transcript, tmp_path)), transcript


def test_a_failed_find_drops_only_its_own_candidates_and_the_transcript_names_it(tmp_path, monkeypatch):
    start, transcript = _failing_finds(tmp_path, monkeypatch, {"find-2"})

    done = start()

    assert [f.key for f in done.review.findings] == ["find-1", "find-3"]
    assert done.failures == Failures(("find-2",), 0)
    store, slot = Store(tmp_path / "out", "b"), Slot("v", "case", 0, 0)
    counted = dataclasses.replace(done, failures=Failures(("find-2",), 3))
    store.save_run(slot, counted, RunMeta(None, "t"), transcript, tmp_path / "no-artifacts")
    assert store.load_run(slot).failures == Failures(("find-2",), 3)
    path = store.folder(slot) / "run.json"
    saved = json.loads(path.read_text())
    del saved["failures"]
    path.write_text(json.dumps(saved))
    assert store.load_run(slot).failures == Failures()
    assert {"pass": "find-2", "failed": "find-2 died"} in [json.loads(line) for line in transcript.read_text().splitlines()]


def test_a_rate_limit_still_stops_the_run_and_is_not_tolerated_as_a_failed_find(tmp_path, monkeypatch):
    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        raise agent.RateLimited(None)

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    find = {"kind": "find", "model": "m", "tools": ["references"]}
    variant = _pipeline_variant(tmp_path, [find, {"kind": "pool"}])
    request = Request(tmp_path, None, "ask", None, ("Read",), 1, 1)

    with pytest.raises(agent.RateLimited):
        asyncio.run(pipeline.review(request, variant, None, tmp_path / "work", tmp_path / "t", tmp_path))


def test_the_run_fails_only_when_every_find_pass_fails(tmp_path, monkeypatch):
    start, _ = _failing_finds(tmp_path, monkeypatch, {"find-1", "find-2", "find-3"})

    with pytest.raises(NoReview, match="every find pass failed"):
        start()


def test_a_failed_vote_keeps_its_candidate_in_its_own_section_unruled_and_a_ruled_out_one_is_dropped(tmp_path, monkeypatch):
    passes, _ = _passes(tmp_path, monkeypatch, None)

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        if model is Review:
            return review(), Usage("m", 0, 1, 0, "none")
        if '"key": "dead"' in prompt:
            raise NoReview("vote died")
        return _bar(holds=False), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.pool = [placed(item("dead"), "known_limit"), item("no")]
    passes.transcript = tmp_path / "t"

    asyncio.run(passes.winnow(WinnowPass("m", None, votes=1)))

    kept = Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings
    assert [(f.key, f.section) for f in kept] == [("dead", "known_limit")]
    assert passes.failures() == Failures((), 1)
    lines = [json.loads(line) for line in (tmp_path / "t").read_text().splitlines()]
    assert next(l for l in lines if l.get("key") == "dead" and "ruled" in l)["ruled"] is False
    assert next(l for l in lines if l.get("key") == "no" and "ruled" in l)["ruled"] is True


def test_a_winnow_whose_every_vote_fails_gives_no_review(tmp_path, monkeypatch):
    passes, _ = _passes(tmp_path, monkeypatch, None)

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        raise NoReview("vote died")

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.pool = [item("a"), item("b")]
    passes.transcript = tmp_path / "t"

    with pytest.raises(NoReview, match="every winnow vote failed"):
        asyncio.run(passes.winnow(WinnowPass("m", None, votes=1)))


def test_a_failed_judge_ruling_keeps_its_candidate_unruled_and_the_others_are_placed_by_their_rulings(tmp_path, monkeypatch):
    passes, _ = _passes(tmp_path, monkeypatch, None)

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        if model is Review:
            return review(), Usage("m", 0, 1, 0, "none")
        if '"key": "dead"' in prompt:
            raise NoReview("ruling died")
        return _ruling(at_base=True) if '"key": "old"' in prompt else _ruling(holds=False), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.pool = [placed(item("dead"), "known_limit"), item("old"), item("no")]
    passes.transcript = tmp_path / "t"

    asyncio.run(passes.judge(JudgePass("m", None)))

    kept = Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings
    assert [(f.key, f.section) for f in kept] == [("dead", "known_limit"), ("old", "already_there")]
    assert passes.failures() == Failures((), 1)


def test_the_judge_gives_no_review_when_every_ruling_fails(tmp_path, monkeypatch):
    passes, _ = _passes(tmp_path, monkeypatch, None)

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        raise NoReview("ruling died")

    monkeypatch.setattr(agent, "ask", fake_ask)
    passes.pool = [item("a"), item("b")]
    passes.transcript = tmp_path / "t"

    with pytest.raises(NoReview, match="every judge ruling failed"):
        asyncio.run(passes.judge(JudgePass("m", None)))


def test_a_bar_winnow_keeps_a_candidate_in_its_own_section(tmp_path, monkeypatch):
    passes, _ = _winnowing(tmp_path, monkeypatch, {"a": _bar()}, [])
    passes.pool = [placed(item("a"), "known_limit")]

    asyncio.run(passes.winnow(WinnowPass("m", None)))

    kept = Candidates.model_validate_json((passes.inputs / "kept.json").read_text()).findings
    assert [f.section for f in kept] == ["known_limit"]


def test_ci_and_max_recall_load_the_same_finds(tmp_path):
    defs = yaml.safe_load((Path(__file__).parents[1] / "variants.yaml").read_text())
    named = {v.name: v for v in load_variants(defs, REPO)}

    assert named["ci"].passes[:5] == named["max-recall"].passes[:5]
