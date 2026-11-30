"""Tools the reviewer calls, served in-process: the hunk queue, references and complexity."""

import secrets
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Literal

import lizard
from claude_agent_sdk import McpSdkServerConfig, SdkMcpTool, create_sdk_mcp_server, tool

from . import diff

SERVER = "trier"
REFERENCE_LINES = 200
COMPLEXITY_FUNCTIONS = 50

Order = Literal["forward", "reversed"]
TOOL_NAMES = {
    "hunks": (f"mcp__{SERVER}__next_hunk", f"mcp__{SERVER}__record_hunk"),
    "references": (f"mcp__{SERVER}__references",),
    "complexity": (f"mcp__{SERVER}__complexity",),
}


@dataclass(frozen=True)
class Hunk:
    """One changed region of a file: its head-side lines, under an id only next_hunk shows."""

    id: str
    path: str
    start: int
    end: int
    text: str


VERDICTS = ("nothing", "candidate")


@dataclass
class HunkQueue:
    """The hunks of a pass, handed out one at a time and closed by a verdict each."""

    _hunks: list[Hunk]
    _handed: list[str] = field(default_factory=list)
    _verdicts: dict[str, tuple[str, list[str]]] = field(default_factory=dict)

    def next(self) -> Hunk | None:
        """The next hunk not handed out yet, or None."""
        hunk = next((h for h in self._hunks if h.id not in self._handed), None)
        if hunk is not None:
            self._handed.append(hunk.id)
        return hunk

    def record(self, id: str, verdict: str, keys: list[str]) -> None:
        """Close a hunk with a verdict and its keys. Raises on an unknown id or a verdict the queue does not allow."""
        if id not in {h.id for h in self._hunks}:
            raise ValueError(f"no hunk has the id {id!r}")
        if verdict not in VERDICTS:
            raise ValueError(f"verdict {verdict!r} is not one of {VERDICTS}")
        self._verdicts[id] = (verdict, keys)

    def unrecorded(self) -> list[Hunk]:
        """The hunks without a verdict, handed out or not."""
        return [h for h in self._hunks if h.id not in self._verdicts]

    def handed(self) -> set[str]:
        """The ids of the hunks handed out so far."""
        return set(self._handed)

    def remaining(self) -> int:
        """How many hunks are not handed out yet."""
        return len(self._hunks) - len(self._handed)

    def recorded(self) -> int:
        """How many hunks have a verdict."""
        return len(self._verdicts)

    def total(self) -> int:
        """How many hunks the review has."""
        return len(self._hunks)


def hunks(diff_text: str, order: Order, chunk: int | None = None) -> list[Hunk]:
    """Parse a unified diff made with context into hunks of head-side lines, in diff order or reversed.

    With `chunk`, a hunk longer than that many lines becomes consecutive hunks of at most `chunk` lines.
    """
    found: list[Hunk] = []
    ids: set[str] = set()
    for read in diff.hunks(diff_text):
        lines = read.text.split("\n")
        long = chunk is not None and len(lines) > chunk
        for offset in range(0, len(lines), chunk) if long else [0]:
            piece = lines[offset:offset + chunk] if long else lines
            id = secrets.token_hex(3)
            while id in ids:
                id = secrets.token_hex(3)
            ids.add(id)
            end = read.start + offset + len(piece) - 1 if long else read.end
            found.append(Hunk(id, read.path, read.start + offset, end, "\n".join(piece)))
    return found if order == "forward" else found[::-1]


def _inside(checkout: Path, relative: str) -> Path:
    resolved = (checkout / relative).resolve()
    if not resolved.is_relative_to(checkout.resolve()):
        raise ValueError(f"{relative!r} is outside the checkout")
    return resolved


def _text(text: str) -> dict[str, Any]:
    return {"content": [{"type": "text", "text": text}]}


def _next_hunk(queue: HunkQueue) -> str:
    hunk = queue.next()
    if hunk is None:
        return "no hunks left"
    return f"hunk {hunk.id}: {hunk.path} lines {hunk.start}-{hunk.end}, {queue.remaining()} left after this one\n{hunk.text}"


def _references(checkout: Path, symbol: str, path: str | None) -> str:
    target = _inside(checkout, path).relative_to(checkout.resolve()) if path else Path(".")
    found = subprocess.run(
        ["rg", "-n", "-w", "-F", "--no-heading", "-e", symbol, "--", str(target)], cwd=checkout, capture_output=True, text=True
    )
    if found.returncode > 1:
        raise ValueError(found.stderr.strip())
    lines = found.stdout.splitlines()
    cut = f"\nCut at {REFERENCE_LINES} of {len(lines)} lines." if len(lines) > REFERENCE_LINES else ""
    return "\n".join(lines[:REFERENCE_LINES]) + cut if lines else "no matches"


def _complexity(checkout: Path, path: str) -> str:
    functions = sorted(lizard.analyze_file(str(_inside(checkout, path))).function_list, key=lambda f: -f.cyclomatic_complexity)
    return "\n".join(f"{f.cyclomatic_complexity} {f.name} line {f.start_line}" for f in functions[:COMPLEXITY_FUNCTIONS]) or "no functions"


def server(checkout: Path, queue: HunkQueue | None) -> McpSdkServerConfig:
    """The in-process tool server: references and complexity, plus the hunk tools when there is a queue."""
    path_schema = {"type": "string", "description": "Path relative to the checkout root."}

    @tool("references", "Word matches of a symbol in the checkout, as path:line:text.", {
        "type": "object", "properties": {"symbol": {"type": "string"}, "path": path_schema}, "required": ["symbol"],
    })
    async def references(args: dict) -> dict:
        return _text(_references(checkout, args["symbol"], args.get("path")))

    @tool("complexity", "Cyclomatic complexity of each function in a file, highest first.", {
        "type": "object", "properties": {"path": path_schema}, "required": ["path"],
    })
    async def complexity(args: dict) -> dict:
        return _text(_complexity(checkout, args["path"]))

    served: list[SdkMcpTool[Any]] = [references, complexity]
    if queue is not None:
        @tool("next_hunk", "The next changed hunk: its id, path, line range and text.", {"type": "object", "properties": {}})
        async def next_hunk(args: dict) -> dict:
            return _text(_next_hunk(queue))

        @tool("record_hunk", "Close a hunk. Give 'nothing' or 'candidate', and the keys of the candidates it raised.", {
            "type": "object",
            "properties": {
                "id": {"type": "string"},
                "verdict": {"type": "string", "enum": list(VERDICTS)},
                "keys": {"type": "array", "items": {"type": "string"}},
            },
            "required": ["id", "verdict", "keys"],
        })
        async def record_hunk(args: dict) -> dict:
            queue.record(args["id"], args["verdict"], args["keys"])
            return _text(f"recorded {args['id']}")

        served += [next_hunk, record_hunk]
    return create_sdk_mcp_server(SERVER, tools=served)
