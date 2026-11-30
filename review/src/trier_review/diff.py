"""The one place that runs `git diff` and reads a unified diff: the hunks of a change, and which new-side lines it touches."""

import re
import subprocess
from dataclasses import dataclass
from pathlib import Path

HUNK_HEADER = re.compile(r"^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")
EMPTY_TREE = "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
COMMENT_STARTS = ("#", "//", "/*", '"""')


@dataclass(frozen=True)
class Hunk:
    """One changed region of a file: its head-side lines, from `start` to `end` inclusive, and their text."""

    path: str
    start: int
    end: int
    text: str


@dataclass(frozen=True)
class ChangedLines:
    """The added or changed lines of each file in a diff."""

    _lines: dict[str, frozenset[int]]

    def shows(self, path: str, line: int) -> bool:
        """Whether the diff adds or changes this line of the new side."""
        return line in self._lines.get(path, frozenset())

    def files(self) -> dict[str, frozenset[int]]:
        """The changed new-side lines of each file the diff adds lines to."""
        return dict(self._lines)


def hunks(diff_text: str) -> list[Hunk]:
    """Read a unified diff, with any amount of context, into hunks in diff order. A deleted file has none."""
    found: list[Hunk] = []
    path: str | None = None
    lines = iter(diff_text.splitlines())
    for text in lines:
        if text.startswith("+++ "):
            target = text[4:]
            path = target.removeprefix("b/") if target != "/dev/null" else None
        elif path is not None and (header := HUNK_HEADER.match(text)):
            old_left = int(header[1]) if header[1] is not None else 1
            count = int(header[3]) if header[3] is not None else 1
            new_left = count
            body: list[str] = []
            while old_left > 0 or new_left > 0:
                line = next(lines)
                if line.startswith("\\"):
                    continue
                if line[:1] != "+":
                    old_left -= 1
                if line[:1] != "-":
                    new_left -= 1
                    body.append(line[1:])
            start = int(header[2])
            found.append(Hunk(path, start, start + count - 1, "\n".join(body)))
    return found


def parse(diff_text: str) -> ChangedLines:
    """The new-side lines a unified diff made with --unified=0 touches."""
    lines: dict[str, set[int]] = {}
    for hunk in hunks(diff_text):
        lines.setdefault(hunk.path, set()).update(range(hunk.start, hunk.end + 1))
    return ChangedLines({path: frozenset(found) for path, found in lines.items()})


def is_doc(path: str) -> bool:
    """Whether a path is a doc: a .md, .rst or .txt file, or anything under a `docs` folder."""
    return path.endswith((".md", ".rst", ".txt")) or "docs" in path.split("/")[:-1]


def _edits(diff_text: str) -> list[tuple[str, list[str]]]:
    """Each changed file of a unified diff with its changed lines that are comments, in diff order."""
    found: list[tuple[str, list[str]]] = []
    in_docstring = False
    for line in diff_text.splitlines():
        if line.startswith("diff --git "):
            found.append((line.rsplit(" b/", 1)[-1], []))
        elif line.startswith("@@"):
            in_docstring = False
        elif found and line[:1] in ("+", "-", " ") and not line.startswith(("+++ ", "--- ")):
            text = line[1:].strip()
            if line[0] != " " and (in_docstring or text.startswith(COMMENT_STARTS)):
                found[-1][1].append(text)
            if line[0] != "-" and text.count('"""') % 2:
                in_docstring = not in_docstring
    return found


def touches_code(diff_text: str) -> bool:
    """Whether the diff changes a file that is not a doc."""
    return any(not is_doc(path) for path, _ in _edits(diff_text))


def touches_docs(diff_text: str) -> bool:
    """Whether the diff changes a doc, or adds or removes a comment line in another file."""
    return any(is_doc(path) or comments for path, comments in _edits(diff_text))


def git_diff(cwd: Path, base: str | None, head: str, context: int) -> str:
    """The diff of `head` against its merge base with `base`, or against the empty tree when `base` is None."""
    revisions = [f"{base}...{head}"] if base else [EMPTY_TREE, head]
    return subprocess.run(
        ["git", "diff", f"--unified={context}", "--no-color", *revisions], cwd=cwd, capture_output=True, text=True, check=True
    ).stdout


def tree_diff(cwd: Path, since: str, head: str, context: int) -> str:
    """The diff between the trees of `since` and `head`, with no merge base, so a rebase does not show the whole branch as new."""
    return subprocess.run(
        ["git", "diff", f"--unified={context}", "--no-color", since, head], cwd=cwd, capture_output=True, text=True, check=True
    ).stdout


def changed_lines(checkout: Path, base: str) -> ChangedLines:
    """The lines HEAD changes against the merge base with `base`."""
    return parse(git_diff(checkout, base, "HEAD", 0))
