import subprocess
from pathlib import Path

import pytest

from trier_review import cases
from trier_review.cases import Case, Replay, Settings
from trier_review.pull import PullRequest

REPO_ROOT = Path(__file__).resolve().parents[2]


def git(cwd: Path, *args: str) -> str:
    env = {
        "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "PATH": "/usr/bin:/bin",
        "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.com",
        "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.com",
    }
    return subprocess.run(["git", *args], cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout.strip()


def test_load_reads_the_scaffold_and_replay_cases():
    names = {c.name for c in cases.load(REPO_ROOT / "evals", REPO_ROOT)}
    assert {"change-review", "function-scope-review", "python-service-review", "rust-workspace-review"} <= names
    assert {"pr-5-review-ci", "pr-6-driver-beta"} <= names


def write_replay(root: Path, ledger: str) -> Path:
    folder = root / "evals" / "replays" / "pr"
    folder.mkdir(parents=True)
    (folder / "case.yaml").write_text("name: pr\nreplay:\n  pull: 1\n  title: t\n  body: b\n  base: x\n  heads: [h0, h1]\n")
    (folder / "ledger.yaml").write_text(ledger)
    return root / "evals"


ENTRY = "- key: a\n  title: A\n  kind: defect\n  section: action_item\n  real: true\n  files: [a.py]\n"


def test_load_names_the_case_and_entry_of_a_ledger_entry_that_does_not_fit(tmp_path):
    evals = write_replay(tmp_path, ENTRY.replace("action_item", "elsewhere") + "  present: [0]\n")

    with pytest.raises(ValueError, match=r"(?s)pr: ledger entry a: .*section"):
        cases.load(evals, tmp_path)


def test_load_refuses_a_present_round_outside_the_heads(tmp_path):
    evals = write_replay(tmp_path, ENTRY + "  present: [2]\n")

    with pytest.raises(ValueError, match=r"pr: ledger entry a: .*outside the 2 heads"):
        cases.load(evals, tmp_path)


def test_change_review_checks_out_head_on_the_branch_with_main_as_its_parent(tmp_path):
    case = next(c for c in cases.load(REPO_ROOT / "evals", REPO_ROOT) if c.name == "change-review")
    base = cases.checkout(case, 0, tmp_path / "repo")
    assert base == "main"
    assert git(tmp_path / "repo", "branch", "--show-current") == "add-retry"
    assert git(tmp_path / "repo", "rev-parse", "HEAD~1") == git(tmp_path / "repo", "rev-parse", "main")


def test_replay_checkout_fetches_the_pull_ref_and_shows_no_later_commit(tmp_path):
    source = tmp_path / "source"
    source.mkdir()
    git(source, "init", "-q", "-b", "main")
    shas = []
    for name in ("base", "head", "later"):
        (source / "f.txt").write_text(name)
        git(source, "add", "-A")
        git(source, "commit", "-q", "-m", name)
        shas.append(git(source, "rev-parse", "HEAD"))
    base, head, later = shas
    git(source, "update-ref", "refs/pull/1/head", later)
    git(source, "remote", "add", "origin", str(source))
    case = Case("replay", "ask", Settings((), 1, 1, ()), Replay(source, PullRequest(1, "t", "b"), base, (head,)), ())

    ref = cases.checkout(case, 0, tmp_path / "work")

    work = tmp_path / "work"
    assert ref == "origin/main"
    assert git(work, "rev-parse", "HEAD") == head
    assert git(work, "rev-parse", "origin/main") == base
    assert (work / "f.txt").read_text() == "head"
    assert not (work / ".git" / "FETCH_HEAD").exists()
    assert later not in git(work, "rev-list", "--all")
