import asyncio
import json

import pytest
import yaml
from builders import item, review
from test_pipeline import REPO, _pipeline_variant
from trier_review import agent, pipeline
from trier_review.agent import NoReview, PlanRecord, Request, Usage
from trier_review.batches import load_variants
from trier_review.pipeline import Candidates, FindPass, OPUS, Plan, PlannedPass, PlanPass, PipelineVariant, WinnowPass, parse_passes
from trier_review.render import comment
from trier_review.store import RunMeta, Slot, Store

REASON = "A one-line change to a script."
FIND = {"kind": "find", "model": "claude-opus-5-5", "tools": ["references"]}


def _planned(*passes: dict, parallel: bool = False, variant: str | None = None) -> Plan:
    return Plan(passes=[PlannedPass(**p) for p in passes], variant=variant, parallel=parallel, reason=REASON)


def _block(cost: float) -> dict:
    return {"cost_usd": cost, "recall": 0.5, "clean_items": None, "cases": 3, "note": "a note"}


VARIANTS = [
    {"name": "plain", "model": "m", "planner": _block(0.61)},
    {"name": "queue", "model": "m", "planner": _block(1.9), "passes": [FIND, {"kind": "verify", "model": "m"}]},
    {"name": "pricey", "model": "m", "planner": _block(10.0)},
    {"name": "unlisted", "model": "m"},
    {"name": "replayed", "model": "m", "planner": _block(1.0), "passes": [{"kind": "stored", "batch": "b", "variant": "queue"}, {"kind": "pool"}]},
    {"name": "planned", "model": "m", "planner": _block(1.0), "passes": [{"kind": "plan", "model": "m", "ceiling_usd": 5}], "fallback": [FIND, {"kind": "pool"}]},
]


def _fake_named_review(monkeypatch):
    async def fake_review(request, variant, policy, work, transcript):
        return agent.Run(review(item(variant.name)), [Usage("m", 0.25, 1, 0, "none")])

    monkeypatch.setattr(agent, "review", fake_review)


def _run(tmp_path, monkeypatch, answer, ceiling=25.0, prior=None, prior_head=None, diff="the diff"):
    """Run a plan variant whose fallback is one find and a pool, with ask faked: the planner gives `answer`, or fails when it is an error."""
    prompts: dict[str, str] = {}
    labels: list[str] = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        labels.append(label)
        prompts[label] = prompt
        if model is Plan:
            if isinstance(answer, Exception):
                raise answer
            return answer, Usage("p", 0.1, 1, 0, "none")
        if model is Candidates:
            return Candidates(findings=[item(label)]), Usage("m", 0.5, 1, 0, "none")
        return review(item(label)), Usage("m", 0.5, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda cwd, base, head, context: diff)
    monkeypatch.setattr(pipeline, "tree_diff", lambda cwd, since, head, context: "SINCE THE PRIOR")
    code = tmp_path / "code"
    (code / "review").mkdir(parents=True, exist_ok=True)
    (code / "review" / "STRATEGY.md").write_text("STRATEGY TEXT")
    (code / "review" / "variants.yaml").write_text(yaml.safe_dump(VARIANTS))
    (code / ".claude-plugin").mkdir(exist_ok=True)
    (code / "skills").mkdir(exist_ok=True)
    _fake_named_review(monkeypatch)
    base = _pipeline_variant(tmp_path, [FIND, {"kind": "pool"}])
    variant = PipelineVariant(
        "v", "m", None, None, base.plugin, (PlanPass("planner", None, ceiling),), parallel=True,
        fallback=parse_passes("v", [FIND, {"kind": "pool"}]),
    )
    request = Request(tmp_path, "base", "ask", prior, ("Read",), 1, 1, None, prior_head)
    done = asyncio.run(pipeline.review(request, variant, None, tmp_path / "work", tmp_path / "t", code))
    return done, labels, prompts


def test_a_valid_plan_runs_its_passes_and_its_record_reaches_the_stored_run_and_the_comment(tmp_path, monkeypatch):
    done, labels, _ = _run(tmp_path, monkeypatch, _planned({"kind": "single", "model": OPUS}))

    assert labels == ["plan", "single"]
    assert [f.key for f in done.review.findings] == ["single"]
    assert done.plan == PlanRecord([{"kind": "single", "model": OPUS}], False, REASON, 0.6, None)
    store, slot = Store(tmp_path / "out", "b"), Slot("v", "case", 0, 0)
    store.save_run(slot, done, RunMeta(None, "t"), tmp_path / "t", tmp_path / "no-artifacts")
    assert store.load_run(slot).plan == done.plan
    text = comment(done.review, done.failures, done.plan)
    assert text.endswith(f"**Planner:** ran 1 single, estimated $0.60. Reason: {REASON}")


def test_a_run_saved_before_plans_loads_with_no_plan(tmp_path, monkeypatch):
    done, _, _ = _run(tmp_path, monkeypatch, _planned({"kind": "single", "model": OPUS}))
    store, slot = Store(tmp_path / "out", "b"), Slot("v", "case", 0, 0)
    store.save_run(slot, done, RunMeta(None, "t"), tmp_path / "t", tmp_path / "no-artifacts")
    path = store.folder(slot) / "run.json"
    saved = json.loads(path.read_text())
    del saved["plan"]
    path.write_text(json.dumps(saved))

    assert store.load_run(slot).plan is None


def test_a_named_plain_variant_runs_through_agent_review_and_a_named_pipeline_variant_through_its_passes(tmp_path, monkeypatch):
    done, labels, _ = _run(tmp_path, monkeypatch, _planned(variant="plain"))

    assert labels == ["plan"]
    assert [f.key for f in done.review.findings] == ["plain"]
    assert done.plan == PlanRecord([], False, REASON, 0.61, None, "plain")
    assert [u.cost_usd for u in done.usage] == [0.1, 0.25]
    assert "ran the plain variant, estimated $0.61" in comment(done.review, done.failures, done.plan)

    done, labels, _ = _run(tmp_path / "again", monkeypatch, _planned(variant="queue"))

    assert labels == ["plan", "find-1", "verify"]
    assert [f.key for f in done.review.findings] == ["verify"]
    assert done.plan is not None and done.plan.variant == "queue" and done.plan.fallback is None
    store, slot = Store(tmp_path / "out", "b"), Slot("v", "case", 0, 0)
    store.save_run(slot, done, RunMeta(None, "t"), tmp_path / "t", tmp_path / "no-artifacts")
    assert store.load_run(slot).plan == done.plan


CASES = {
    "an unknown variant": (_planned(variant="nope"), "the variant nope, which variants.yaml does not have"),
    "a variant without a planner block": (_planned(variant="unlisted"), "the variant unlisted, which the planner may not name"),
    "a stored variant": (_planned(variant="replayed"), "the variant replayed, which replays stored runs"),
    "a plan variant": (_planned(variant="planned"), "the variant planned, which is a plan variant"),
    "a variant over the ceiling": (_planned(variant="pricey"), "the variant pricey costs about $10.00, not under the ceiling of $5.00"),
    "a variant and passes": (_planned(FIND, {"kind": "pool"}, variant="plain"), "names a variant and gives passes"),
    "no variant and no passes": (_planned(), "names no variant and gives no passes"),
    "a refused block": (_planned({**FIND, "model": "claude-sonnet-5-5"}, {"kind": "pool"}), "only claude-opus-5-5 is allowed"),
    "a bar winnow": (_planned(FIND, {"kind": "winnow", "model": "claude-sonnet-5-5"}), "only ask examples with 1 vote on claude-sonnet-5-5"),
    "more than one vote": (_planned(FIND, {"kind": "winnow", "model": "claude-sonnet-5-5", "ask": "examples", "votes": 3}), "3 votes"),
    "a pass off the menu": (_planned({"kind": "map", "model": OPUS}, FIND, {"kind": "pool"}), "a map pass, which is not on the menu"),
    "an unknown focus": (_planned({**FIND, "focus": "luck"}, {"kind": "pool"}), "focus 'luck'"),
    "a plan with no ending pass": (_planned(FIND), "the plan is invalid"),
    "a plan over the ceiling": (_planned(*[FIND] * 6, {"kind": "pool"}, parallel=True), "estimated at $7.20, not under the ceiling of $5.00"),
    "a failed planner call": (NoReview("it died"), "the planner gave no answer: it died"),
}


@pytest.mark.parametrize("answer, why", CASES.values(), ids=CASES.keys())
def test_a_plan_that_cannot_run_runs_the_fallback_and_records_why(tmp_path, monkeypatch, answer, why):
    done, labels, _ = _run(tmp_path, monkeypatch, answer, ceiling=5.0)

    assert labels == ["plan", "find-1"]
    assert [f.key for f in done.review.findings] == ["find-1"]
    assert done.plan is not None and why in done.plan.fallback and done.plan.variant is None
    assert "the standard passes ran, not a plan" in comment(done.review, done.failures, done.plan)


def test_the_planner_prompt_holds_the_diff_the_cut_note_the_strategy_and_the_prior_only_when_there_is_one(tmp_path, monkeypatch):
    monkeypatch.setattr(pipeline, "DIFF_BUDGET", 10)
    _, _, prompts = _run(tmp_path, monkeypatch, NoReview("x"), diff="0123456789abcdef")

    plan = prompts["plan"]
    assert "0123456789\n[The diff is cut here: 10 of 16 characters are shown." in plan and "abcdef" not in plan
    assert "STRATEGY TEXT" in plan and pipeline.load_filter(REPO) in plan
    assert (REPO / pipeline.REFERENCES / "finders.md").read_text().strip() in plan
    assert pipeline.MENU in plan and "right-sized cost" in plan
    assert "- plain (about $0.61): a note. Recall 0.50, clean items not measured, over 3 cases." in plan
    assert "- unlisted" not in plan
    assert "This is a re-review." not in plan

    monkeypatch.undo()
    prior = review(item("old"))
    _, _, prompts = _run(tmp_path / "again", monkeypatch, NoReview("x"), prior=prior, prior_head="abc")

    assert "This is a re-review." in prompts["plan"] and "Title of old" in prompts["plan"] and "SINCE THE PRIOR" in prompts["plan"]


def test_the_planned_variants_load_with_the_ci_passes_as_their_fallback_and_ci_stays_unplanned():
    named = {v.name: v for v in load_variants(yaml.safe_load((REPO / "review" / "variants.yaml").read_text()), REPO)}

    for name, model in (("ci-planned", "claude-haiku-5-5"), ("ci-planned-sonnet", "claude-sonnet-5-5")):
        assert named[name].passes == (PlanPass(model, None, 25.0),)
        assert named[name].fallback == named["ci"].passes
        assert named[name].parallel
    assert named["ci"].fallback == ()
    assert sum(isinstance(p, FindPass) for p in named["ci"].passes) == 5 and isinstance(named["ci"].passes[-1], WinnowPass)


def test_a_plan_pass_needs_a_fallback_and_stands_alone_and_a_single_pass_stands_alone(tmp_path):
    plan = {"kind": "plan", "model": "m", "ceiling_usd": 5}
    pool = {"kind": "pool"}

    def load(passes, fallback=None):
        return load_variants([{"name": "v", "model": "m", "passes": passes, **({"fallback": fallback} if fallback else {})}], tmp_path)

    with pytest.raises(ValueError, match="needs a fallback"):
        load([plan])
    with pytest.raises(ValueError, match="plan pass must be the only pass"):
        load([plan, pool], [FIND, pool])
    with pytest.raises(ValueError, match="cannot hold a plan pass"):
        load([plan], [plan])
    with pytest.raises(ValueError, match="goes with a plan pass"):
        load([FIND, pool], [FIND, pool])
    with pytest.raises(ValueError, match="ceiling_usd"):
        load([{"kind": "plan", "model": "m"}], [FIND, pool])
    with pytest.raises(ValueError, match="single pass must be the only pass"):
        load([FIND, {"kind": "single", "model": "m"}])
    [with_context] = load_variants(
        [{"name": "v", "model": "m", "context_model": "small", "passes": [{"kind": "plan", "ceiling_usd": 5}], "fallback": [FIND, pool]}], tmp_path
    )
    assert with_context.passes == (PlanPass("small", None, 5.0),)


PLANNABLE = {
    "baseline", "opus-delegating", "opus-queue-verify", "sonnet-queue-verify", "haiku-queue-verify", "opus-queue-judged",
    "max-recall", "ci", "sonnet-context", "haiku-context", "sonnet-file-split-verify", "sonnet-forward-reversed-blind",
    "max-recall-plus",
}


def test_the_menu_lists_every_plannable_variant_of_variants_yaml_with_its_numbers_and_no_other(tmp_path):
    named = pipeline.load_named(REPO)
    menu = pipeline.variant_menu(named)

    listed = {line[2:].split(" ")[0] for line in menu.splitlines() if line.startswith("- ")}
    assert listed == PLANNABLE == {n for n, v in named.items() if v.planner is not None}
    assert "- baseline (about $0.61): one Opus reader; cheapest full review. Recall 0.39, clean items not measured, over 10 cases." in menu
    assert "- ci (about $10.00): five pooled finders and the owner's-rulings filter; the full review. Recall 0.63, clean items 1.25, over 9 cases." in menu
    assert "- max-recall (about $3.86)" in menu and "clean items 22.5, over 9 cases." in menu
    assert "Unmeasured." in menu and "ci-planned" not in menu
    assert menu.index("- haiku-queue-verify") < menu.index("- ci ")


def test_a_planner_block_needs_a_cost_and_the_planner_reads_the_variants_it_may_name(tmp_path):
    for block in ({"recall": 0.5}, {"cost_usd": 0}, {"cost_usd": "cheap"}, None, "cheap"):
        with pytest.raises(ValueError, match="needs a cost_usd"):
            load_variants([{"name": "v", "model": "m", "planner": block}], tmp_path)
    [variant] = load_variants([{"name": "v", "model": "m", "planner": {"cost_usd": 2, "note": "n"}}], tmp_path)
    assert variant.planner == agent.Planner(2.0, None, None, 0, "n")
    with pytest.raises(ValueError, match="variants.yaml, which is missing"):
        pipeline.load_named(tmp_path)
