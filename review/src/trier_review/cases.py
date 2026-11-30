"""Load cases and build each run's checkout."""

import os
import shutil
import subprocess
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path
from typing import Literal

import yaml
from pydantic import BaseModel, ConfigDict, ValidationError

from .pull import CI_TOOLS, MAX_TURNS, TIMEOUT_S, PullRequest, ask_for
from .findings import Kind

Section = Literal["action_item", "already_there", "known_limit"]

AUTHOR = {"name": "Sam Ortiz", "email": "sam@example.com"}


@dataclass(frozen=True)
class Settings:
    """What bounds a case's run."""

    allowed_tools: tuple[str, ...]
    max_turns: int
    timeout_s: int
    tags: tuple[str, ...]


@dataclass(frozen=True)
class ScaffoldStep:
    """One commit of a built repository: the files copied over the tree, and its message and date."""

    branch: str
    files: Path
    message: str
    date: str


@dataclass(frozen=True)
class Scaffold:
    """A repository built from files. `base` is the branch to diff against, or None to review the whole checkout."""

    steps: tuple[ScaffoldStep, ...]
    base: str | None


@dataclass(frozen=True)
class Replay:
    """A real pull request: one head commit per round, all on top of `base`."""

    repo: Path
    pull: PullRequest
    base: str
    heads: tuple[str, ...]

    def fetch(self, into: Path) -> None:
        """Make a repository at `into` that holds the pull's commits, fetched from the origin of the checkout `repo`."""
        url = _git(self.repo, "remote", "get-url", "origin")
        _git(into, "init", "-q", "-b", "main")
        _git(into, "fetch", "-q", "--no-tags", url, f"refs/pull/{self.pull.number}/head")


@dataclass(frozen=True)
class Grader:
    """One yes-or-no criterion that a judge applies to a report."""

    name: str
    focus: str
    weight: float
    criterion: str


class FindingClass(StrEnum):
    """How a finding stands against the ledger at its round."""

    hit = "hit"  # matches a real entry that is present this round
    stale = "stale"  # matches a real entry that is not present this round
    false = "false"  # matches an entry labeled not real
    unmatched = "unmatched"  # matches no entry


class LedgerEntry(BaseModel):
    """A problem a review of a replayed pull request may raise. `real` says whether a review should raise it in any section: false for a wrong claim, and for trivia not worth naming even as a known limit, such as a caveat the pull request states, a smell that is no issue at the project's size, or a guard against rare input or a loud, quick-to-fix failure. A true problem that is only rare, or that no current caller reaches, is real with section known_limit."""

    model_config = ConfigDict(frozen=True, extra="forbid")

    key: str
    title: str
    kind: Kind
    section: Section
    real: bool
    files: tuple[str, ...]
    present: frozenset[int]
    note: str = ""

    def class_at(self, round: int) -> FindingClass:
        """The class of a finding that matches this entry, in a review of `round`."""
        if not self.real:
            return FindingClass.false
        return FindingClass.hit if round in self.present else FindingClass.stale


Graders = tuple[Grader, ...]
Ledger = tuple[LedgerEntry, ...]


@dataclass(frozen=True)
class Case:
    """A request with a known answer."""

    name: str
    ask: str
    settings: Settings
    source: Scaffold | Replay
    key: Graders | Ledger


def _frontmatter(path: Path) -> tuple[dict, str]:
    _, head, body = path.read_text().split("---\n", 2)
    return yaml.safe_load(head), body.strip()


def _source(raw: dict, folder: Path, repo_root: Path) -> Scaffold | Replay:
    if "replay" in raw:
        replay = raw["replay"]
        pull = PullRequest(replay["pull"], replay["title"], replay["body"])
        return Replay(repo_root, pull, replay["base"], tuple(replay["heads"]))
    scaffold = raw["scaffold"]
    steps = tuple(ScaffoldStep(s["branch"], folder / s["files"], s["message"], s["date"]) for s in scaffold["steps"])
    return Scaffold(steps, scaffold.get("base"))


def _graders(folder: Path) -> Graders:
    graders = []
    for path in sorted((folder / "graders").glob("*.md")):
        meta, criterion = _frontmatter(path)
        graders.append(Grader(path.stem, meta["focus"], float(meta["weight"]), criterion))
    return tuple(graders)


def _ledger(folder: Path, heads: int) -> Ledger:
    entries = []
    for n, raw in enumerate(yaml.safe_load((folder / "ledger.yaml").read_text())):
        where = f"{folder.name}: ledger entry {raw.get('key', f'#{n}')}"
        try:
            entry = LedgerEntry.model_validate(raw)
        except ValidationError as error:
            raise ValueError(f"{where}: {error}") from None
        if not entry.present <= set(range(heads)):
            raise ValueError(f"{where}: present rounds {sorted(entry.present)} are outside the {heads} heads")
        entries.append(entry)
    return tuple(entries)


def _case(folder: Path, repo_root: Path) -> Case:
    raw = yaml.safe_load((folder / "case.yaml").read_text())
    source = _source(raw, folder, repo_root)
    if isinstance(source, Replay):
        ask, settings, key = ask_for(source.pull), Settings(CI_TOOLS, MAX_TURNS, TIMEOUT_S, ()), _ledger(folder, len(source.heads))
    else:
        meta, ask = _frontmatter(folder / "prompt.md")
        settings = Settings(
            tuple(meta.get("allowed_tools", CI_TOOLS)), meta["max_turns"], meta["timeout_seconds"], tuple(meta["tags"])
        )
        key = _graders(folder)
    return Case(raw["name"], ask, settings, source, key)


def load(evals_dir: Path, repo_root: Path) -> list[Case]:
    """Every case under `evals_dir` and `evals_dir/replays`, in name order."""
    files = [*evals_dir.glob("*/case.yaml"), *evals_dir.glob("replays/*/case.yaml")]
    return sorted((_case(f.parent, repo_root) for f in files), key=lambda c: c.name)


def rounds(case: Case) -> int:
    """How many rounds a case reviews: one per head of a replay, one for a scaffold."""
    return len(case.source.heads) if isinstance(case.source, Replay) else 1


def _git(cwd: Path, *args: str, env: dict[str, str] | None = None) -> str:
    return subprocess.run(["git", *args], cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout.strip()


def _scaffold_env(date: str) -> dict[str, str]:
    # A scaffold's commits come out the same on any machine, so the user's git config is left out.
    return {
        **os.environ,
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_AUTHOR_NAME": AUTHOR["name"], "GIT_AUTHOR_EMAIL": AUTHOR["email"],
        "GIT_COMMITTER_NAME": AUTHOR["name"], "GIT_COMMITTER_EMAIL": AUTHOR["email"],
        "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date,
    }


def _scaffold(scaffold: Scaffold, into: Path) -> None:
    current = scaffold.steps[0].branch
    _git(into, "init", "-q", "-b", current, env=_scaffold_env(scaffold.steps[0].date))
    for step in scaffold.steps:
        env = _scaffold_env(step.date)
        if step.branch != current:
            _git(into, "checkout", "-q", "-b", step.branch, env=env)
            current = step.branch
        shutil.copytree(step.files, into, dirs_exist_ok=True)
        _git(into, "add", "-A", env=env)
        _git(into, "-c", "commit.gpgsign=false", "commit", "-q", "-m", step.message, env=env)


def _replay(replay: Replay, round: int, into: Path) -> None:
    head = replay.heads[round]
    replay.fetch(into)
    _git(into, "update-ref", "refs/remotes/origin/main", replay.base)
    _git(into, "checkout", "-q", "--detach", head)
    (into / ".git" / "FETCH_HEAD").unlink()


def checkout(case: Case, round: int, into: Path) -> str | None:
    """Build a fresh repository at `into` for one round. Returns the base ref to review against, or None."""
    into.mkdir(parents=True, exist_ok=True)
    if isinstance(case.source, Replay):
        _replay(case.source, round, into)
        return "origin/main"
    _scaffold(case.source, into)
    return case.source.base
