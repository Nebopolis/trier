from datetime import UTC, datetime

import pytest
from builders import item, review
from test_cases import git
from trier_review import batches, judge
from trier_review.agent import Run, Usage
from trier_review.cli import _score_here, main
from trier_review.store import Batch, RunMeta, Score, Slot, Store

SLOT = Slot("v", "synthetic", 0, 0)
NOW = datetime(2026, 11, 24, 12, 0, tzinfo=UTC)


def make_repo(tmp_path):
    repo = tmp_path / "repo"
    case = repo / "evals" / "synthetic"
    (case / "files").mkdir(parents=True)
    (case / "graders").mkdir()
    (repo / "review").mkdir()
    (repo / "review" / "variants.yaml").write_text("- {name: v, model: m}\n- {name: w, model: m}\n")
    (case / "case.yaml").write_text(
        "name: synthetic\nscaffold:\n  base: main\n  steps:\n    - {branch: main, files: files, message: Initial, date: '2026-11-02T10:00:00Z'}\n"
    )
    (case / "prompt.md").write_text("---\ntags: [t]\nmax_turns: 1\ntimeout_seconds: 1\n---\nask\n")
    (case / "graders" / "g1.md").write_text("---\nfocus: f\nweight: 1\n---\ncriterion\n")
    (case / "files" / "a.txt").write_text("a")
    git(repo, "init", "-q", "-b", "main")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "Initial")
    return repo, git(repo, "rev-parse", "HEAD")


def test_a_batch_holds_the_commit_the_requested_names_and_its_tree_and_a_second_with_the_same_name_fails(tmp_path):
    repo, sha = make_repo(tmp_path)
    (repo / "stray.txt").write_text("uncommitted")
    store = Store(tmp_path / "out", "first")

    batches.create(store, repo / "review", sha, ["v"], [], 2, NOW)

    batch = Batch(sha, NOW.isoformat(), 2, ["v"], [])
    assert store.batch() == batch
    assert (store.code / "evals" / "synthetic" / "case.yaml").exists()
    assert not (store.code / "stray.txt").exists()
    variants, cases = batches.inputs(store, repo)
    assert ([v.name for v in variants], [c.name for c in cases]) == (["v"], ["synthetic"])
    with pytest.raises(FileExistsError):
        batches.create(store, repo, sha, [], [], 1, NOW)
    assert store.batch() == batch


def test_a_batch_with_an_unknown_variant_name_leaves_no_folder(tmp_path):
    repo, sha = make_repo(tmp_path)
    store = Store(tmp_path / "out", "bad")
    batches.create(store, repo, sha, ["nope"], [], 1, NOW)

    with pytest.raises(ValueError, match="unknown variant nope; the batch's code has v, w"):
        batches.inputs(store, repo)

    assert not store.root.exists()


def test_a_score_set_is_named_by_the_judge_and_answer_key_commits(tmp_path, monkeypatch):
    repo, first = make_repo(tmp_path)
    git(repo, "commit", "-q", "--allow-empty", "-m", "Second")
    second = git(repo, "rev-parse", "HEAD")
    store = Store(tmp_path / "out", "a")
    batches.create(store, repo, first, [], [], 1, NOW)
    store.save_run(SLOT, Run(review(item()), [Usage("m", 1.0, 1, 1.0, "none")]), RunMeta(None, "t"), tmp_path / "none", tmp_path / "no-artifacts")

    async def grade(report, grader, policy):
        return judge.Verdict(reason="r", passed=True)

    monkeypatch.setattr(judge, "grade", grade)
    _score_here(store, repo, first, second, 1)

    named = store.root / "scores" / f"{first[:12]}-{second[:12]}" / "v" / "synthetic" / "rep0" / "round0" / "score.json"
    assert named.exists()
    assert (tmp_path / "out" / "keys" / second[:12] / "evals").is_dir()


def test_a_report_over_two_batches_has_a_batch_column_and_one_set_of_rows_for_each(tmp_path, monkeypatch, capsys):
    repo, sha = make_repo(tmp_path)
    monkeypatch.chdir(repo)
    out = tmp_path / "out"
    for id in ("a", "b"):
        store = Store(out, id)
        batches.create(store, repo, sha, [], [], 1, NOW)
        store.save_run(SLOT, Run(review(item()), [Usage("m", 1.0, 1, 1.0, "none")]), RunMeta(None, "t"), tmp_path / "none", tmp_path / "no-artifacts")
    Store(out, "a").save_score(SLOT, f"{sha[:12]}-{sha[:12]}", Score({"g1": True}, {}, {}, {}))

    main(["report", "--batch", "a", "--batch", "b", "--out", str(out)])

    header, first, second = capsys.readouterr().out.splitlines()[:3]
    assert header.split()[:2] == ["batch", "variant"]
    assert first.split()[:2] == ["a", "v"]
    assert second.split()[:2] == ["b", "v"]
    assert first.split()[header.split().index("grade")] == "1.00"
    assert second.split()[header.split().index("unscored")] == "1"


def test_a_report_of_a_batch_with_no_runs_says_none_matched(tmp_path, monkeypatch, capsys):
    repo, sha = make_repo(tmp_path)
    monkeypatch.chdir(repo)
    batches.create(Store(tmp_path / "out", "empty"), repo, sha, [], [], 1, NOW)

    main(["report", "--batch", "empty", "--out", str(tmp_path / "out")])

    assert capsys.readouterr().out.splitlines()[1] == "no runs matched"
