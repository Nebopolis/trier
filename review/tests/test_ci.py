import json
import shutil
from pathlib import Path

import pytest
from builders import item, review
from test_pipeline import _code_tree, _owner, with_guidance
from trier_review import agent, ci, diff, pipeline, render
from trier_review.agent import Failures, Usage
from trier_review.pipeline import Candidates


def _run_ci(tmp_path, monkeypatch, prior_report=None, reviewed=None):
    """Run ci.main with ask faked, the planner failing; returns the written output, the labels, the prompts and the repo.

    Given `reviewed`, the review runs in that folder and reads trier's files from the repo through TRIER_REPO.
    """
    repo = tmp_path / "repo"
    (repo / "review").mkdir(parents=True)
    shutil.copy(Path(__file__).parents[1] / "variants.yaml", repo / "review" / "variants.yaml")
    shutil.copy(Path(__file__).parents[1] / "STRATEGY.md", repo / "review" / "STRATEGY.md")
    (repo / ".claude-plugin").mkdir()
    with_guidance(repo)
    _code_tree(repo, {"one": "key-one"})
    labels: list[str] = []
    prompts: dict[str, str] = {}

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        labels.append(label)
        prompts[label] = prompt
        used = Usage("m", 0.5, 1, 0, "none")
        if model is pipeline.Plan:
            raise agent.NoReview("the planner gave no answer")
        if model is Candidates:
            return Candidates(findings=[item("found")]), used
        if model is pipeline.Review:
            return review(item("found")), used
        return _owner(), used

    monkeypatch.setattr(agent, "ask", fake_ask)
    monkeypatch.setattr(pipeline, "git_diff", lambda *args: "")
    monkeypatch.setattr(diff, "changed_lines", lambda checkout, base: diff.parse("+++ b/a.py\n@@ -0,0 +1 @@\n+x\n"))
    if reviewed is None:
        monkeypatch.chdir(repo)
    else:
        reviewed.mkdir()
        monkeypatch.chdir(reviewed)
        monkeypatch.setenv("TRIER_REPO", str(repo))
    for name, value in {"BASE": "base", "PR_NUMBER": "7", "PR_TITLE": "t", "PR_BODY": "b", "HEAD_SHA": "newhead"}.items():
        monkeypatch.setenv(name, value)
    if prior_report is not None:
        monkeypatch.setenv("PRIOR_REPORT", str(prior_report))
    out = tmp_path / "out.json"

    ci.main(out)

    return json.loads(out.read_text()), labels, prompts, repo


def test_ci_runs_the_ci_variant_through_the_pipeline_and_writes_the_merged_reviews_report_and_comments(tmp_path, monkeypatch):
    written, labels, prompts, repo = _run_ci(tmp_path, monkeypatch)
    assert "Title of found" in written["report"]
    assert [c["path"] for c in written["comments"]] == ["a.py"]
    assert written["action_items"] == 1
    assert sorted(label for label in labels if label.startswith("find-")) == [f"find-{n}" for n in range(1, 6)]
    assert "winnow" in labels and labels.count("merge") == 1
    focuses = pipeline.load_focuses(repo)
    for number, name in enumerate(("requirements", "producers", "touched", "absence"), 2):
        assert focuses[name] in prompts[f"find-{number}"]
    assert pipeline.load_filter(repo) in prompts["winnow"]
    carried = render.read_report(written["report"])
    assert (carried.head, carried.review) == ("newhead", review(item("found")))


def test_trier_repo_lets_the_review_run_in_another_checkout(tmp_path, monkeypatch):
    written, _, _, _ = _run_ci(tmp_path, monkeypatch, reviewed=tmp_path / "other")
    assert "Title of found" in written["report"]


def _comments(path, *bodies):
    """The bot's comments as the workflow writes them, newest first."""
    path.write_text(json.dumps([{"body": body} for body in bodies]))
    return path


def test_a_prior_report_gives_the_planner_the_earlier_review_and_its_partiality_and_a_head_the_checkout_lacks_does_not_stop_it(tmp_path, monkeypatch):
    posted = render.comment(review(item("earlier-problem")), Failures(("find-2",), 3), head="oldhead")
    comments = _comments(tmp_path / "prior.json", "newer comment without a block", posted, "an older comment")

    _, _, prompts, _ = _run_ci(tmp_path, monkeypatch, comments)

    plan = prompts["plan"]
    assert "This is a re-review" in plan and "earlier-problem" in plan and "oldhead" in plan
    assert "gone from this checkout's history" in plan
    assert "find-2" in plan and "3 candidate(s) went unruled" in plan


def test_the_newest_comment_the_renderer_can_read_is_the_prior(tmp_path, monkeypatch):
    newer = render.comment(review(item("newer-problem")), head="newerhead")
    older = render.comment(review(item("older-problem")), head="olderhead")
    comments = _comments(tmp_path / "prior.json", "corrupt <!-- trier-review:v1 bm90IGd6aXA= -->", newer, older)

    _, _, prompts, _ = _run_ci(tmp_path, monkeypatch, comments)

    assert "newer-problem" in prompts["plan"] and "older-problem" not in prompts["plan"]


def test_no_prior_report_variable_gives_a_first_review(tmp_path, monkeypatch):
    monkeypatch.delenv("PRIOR_REPORT", raising=False)

    _, _, prompts, _ = _run_ci(tmp_path, monkeypatch)

    assert "This is a re-review" not in prompts["plan"]


@pytest.mark.parametrize("bodies", [None, [], ["no block here"], ["<!-- trier-review:v1 bm90IGd6aXA= -->"]])
def test_a_missing_file_no_comments_no_block_and_a_corrupt_block_each_give_a_first_review(tmp_path, monkeypatch, capsys, bodies):
    report = tmp_path / "prior.json"
    if bodies is not None:
        _comments(report, *bodies)

    _, _, prompts, _ = _run_ci(tmp_path, monkeypatch, report)

    assert "This is a re-review" not in prompts["plan"]
    assert "first review" in capsys.readouterr().err
