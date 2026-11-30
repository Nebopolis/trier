"""How much of a change a review read."""

import tempfile
from dataclasses import dataclass
from pathlib import Path

from .cases import Replay
from .diff import ChangedLines, git_diff, parse


@dataclass(frozen=True)
class Coverage:
    """The share of a change's added or modified lines, and of its changed files, that Read calls covered."""

    lines: float
    files: float


def _fetch_diff(replay: Replay, head: str) -> str:
    with tempfile.TemporaryDirectory() as temp:
        replay.fetch(Path(temp))
        return git_diff(Path(temp), replay.base, head, 0)


def replay_diff(diffs: Path, replay: Replay, round: int) -> ChangedLines:
    """The lines a round's head changes against the replay's base.

    The diff text is fetched once, from the pull ref at the checkout's origin, and kept in `diffs`.
    """
    head = replay.heads[round]
    saved = diffs / f"{replay.base}-{head}.diff"
    if not saved.exists():
        text = _fetch_diff(replay, head)
        saved.parent.mkdir(parents=True, exist_ok=True)
        partial = saved.with_suffix(".part")
        partial.write_text(text)
        partial.replace(saved)
    return parse(saved.read_text())


def _read_span(call: dict) -> tuple[str, range] | None:
    if call.get("tool") != "Read":
        return None
    given = call.get("input", {})
    path = given.get("file_path")
    if not isinstance(path, str):
        return None
    start = given.get("offset") or 1
    limit = given.get("limit")
    return path, range(start, start + limit) if limit else range(start, 10**9)


def read_coverage(changed: ChangedLines, calls: list[dict]) -> Coverage | None:
    """What the Read calls of a transcript cover of a change, or None when the change adds no lines.

    A transcript path is absolute in a checkout that is gone, so it matches a changed path by its tail.
    """
    wanted = changed.files()
    if not wanted:
        return None
    spans = [s for call in calls if (s := _read_span(call))]
    covered_lines = total = covered_files = 0
    for path, lines in wanted.items():
        spans_here = [r for file, r in spans if file == path or file.endswith("/" + path)]
        hit = {n for n in lines if any(n in r for r in spans_here)}
        covered_lines += len(hit)
        total += len(lines)
        covered_files += bool(hit)
    return Coverage(covered_lines / total, covered_files / len(wanted))
