"""Results on disk: one folder per batch."""

import json
import os
import shutil
from collections.abc import Iterator
from dataclasses import asdict, dataclass
from pathlib import Path

from pydantic import TypeAdapter

from .agent import Failures, PlanRecord, Run, Usage
from .cases import FindingClass
from .findings import Finding, Review

FINDINGS = TypeAdapter(list[Finding])


@dataclass(frozen=True)
class Slot:
    """One review run in the matrix: a variant on a case, for one repeat and one round."""

    variant: str
    case: str
    repeat: int
    round: int


@dataclass(frozen=True)
class RunMeta:
    """What a run reviewed and when it started."""

    head: str | None
    started_at: str


@dataclass(frozen=True)
class Batch:
    """One experiment, written once: the commit its runs come from, the repeats, and the variant and case names asked for, where none means all."""

    commit: str
    created: str
    repeats: int
    variants: list[str]
    cases: list[str]


@dataclass(frozen=True)
class CandidateMatches:
    """The judge's results for the pooled candidates of a pipeline run's find passes, keyed as scored (a repeated key gets a suffix)."""

    matches: dict[str, str | None]
    classes: dict[str, FindingClass]
    reasons: dict[str, str]


@dataclass(frozen=True)
class Score:
    """A run's judge results: grader name to passed, finding key to the ledger entry it matched and its class, and the judge's reason for each. `candidates` holds the same for the find passes' candidates, or None for a run with no find passes."""

    grades: dict[str, bool]
    matches: dict[str, str | None]
    classes: dict[str, FindingClass]
    reasons: dict[str, str]
    candidates: CandidateMatches | None = None


def default_out() -> Path:
    """Where results go unless told otherwise."""
    state = os.environ.get("XDG_STATE_HOME") or str(Path.home() / ".local" / "state")
    return Path(state) / "trier-review" / "results"


class Store:
    """One batch's folder in the results folder."""

    def __init__(self, results: Path, id: str):
        self.results = results
        self.id = id
        self.root = results / "batches" / id
        self.code = self.root / "code"

    def _path(self, slot: Slot) -> Path:
        return self.root / "runs" / slot.variant / slot.case / f"rep{slot.repeat}" / f"round{slot.round}"

    def _score_path(self, slot: Slot, key: str) -> Path:
        run = self._path(slot).relative_to(self.root / "runs")
        return self.root / "scores" / key / run / "score.json"

    def _write(self, path: Path, data: dict) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        temp = path.with_suffix(".tmp")
        temp.write_text(json.dumps(data, indent=2))
        temp.replace(path)

    def write_batch(self, batch: Batch) -> None:
        """Write the batch's record."""
        self._write(self.root / "batch.json", asdict(batch))

    def batch(self) -> Batch:
        """Read the batch's record."""
        return Batch(**json.loads((self.root / "batch.json").read_text()))

    def folder(self, slot: Slot) -> Path:
        """The slot's folder, made if missing."""
        path = self._path(slot)
        path.mkdir(parents=True, exist_ok=True)
        return path

    def load_transcript(self, slot: Slot) -> list[dict]:
        """The tool calls of a run, one per line as written, or none when the run has no transcript."""
        path = self._path(slot) / "transcript.jsonl"
        if not path.exists():
            return []
        return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]

    def has_run(self, slot: Slot) -> bool:
        """Whether the slot has a finished run."""
        return (self._path(slot) / "run.json").exists()

    def save_run(self, slot: Slot, run: Run, meta: RunMeta, transcript: Path, artifacts: Path) -> None:
        """Write a finished run with the transcript its attempt wrote and the artifacts folder when it has one, and drop the failure an earlier attempt left."""
        folder = self.folder(slot)
        self._take(transcript, folder / "transcript.jsonl")
        if artifacts.exists():
            part = folder / "artifacts.part"
            shutil.rmtree(part, ignore_errors=True)
            shutil.copytree(artifacts, part)
            shutil.rmtree(folder / "artifacts", ignore_errors=True)
            part.replace(folder / "artifacts")
        self._write(folder / "run.json", {
            "case": slot.case, "variant": slot.variant, **asdict(meta),
            "review": run.review.model_dump(mode="json"), "usage": [asdict(u) for u in run.usage],
            "candidates": None if run.candidates is None else FINDINGS.dump_python(run.candidates, mode="json"),
            "failures": {"passes": list(run.failures.passes), "unruled": run.failures.unruled},
            "plan": None if run.plan is None else asdict(run.plan),
        })
        for stale in ("failed.json", "failed-transcript.jsonl"):
            (folder / stale).unlink(missing_ok=True)

    def _take(self, transcript: Path, into: Path) -> None:
        # An attempt that wrote no tool call has no file; its record is then an empty transcript.
        temp = into.with_suffix(".tmp")
        temp.write_bytes(transcript.read_bytes() if transcript.exists() else b"")
        temp.replace(into)

    def load_run(self, slot: Slot) -> Run:
        """Read a finished run."""
        data = json.loads((self._path(slot) / "run.json").read_text())
        candidates = data["candidates"]
        return Run(
            Review.model_validate(data["review"]), [Usage(**u) for u in data["usage"]],
            None if candidates is None else FINDINGS.validate_python(candidates),
            # A run saved before failures were recorded tolerated none.
            Failures(tuple(data["failures"]["passes"]), data["failures"]["unruled"]) if "failures" in data else Failures(),
            PlanRecord(**data["plan"]) if data.get("plan") else None,
        )

    def save_failure(self, slot: Slot, message: str, transcript: Path) -> None:
        """Record the last failure of a slot with its attempt's transcript. A later attempt that succeeds clears it."""
        folder = self.folder(slot)
        self._take(transcript, folder / "failed-transcript.jsonl")
        self._write(folder / "failed.json", {"message": message})

    def save_score(self, slot: Slot, key: str, score: Score) -> None:
        """Write a run's judge results under an answer key."""
        self._write(self._score_path(slot, key), asdict(score))

    def load_score(self, slot: Slot, key: str) -> Score | None:
        """Read a run's judge results under an answer key, or None when it has none."""
        path = self._score_path(slot, key)
        if not path.exists():
            return None
        data = json.loads(path.read_text())
        found = data["candidates"]
        candidates = found and CandidateMatches(
            found["matches"], {k: FindingClass(c) for k, c in found["classes"].items()}, found["reasons"]
        )
        return Score(**{**data, "classes": {k: FindingClass(c) for k, c in data["classes"].items()}, "candidates": candidates})

    def _slots(self, name: str) -> Iterator[Slot]:
        for file in sorted(self.root.glob(f"runs/*/*/rep*/round*/{name}")):
            round_dir = file.parent
            rep_dir, case_dir = round_dir.parent, round_dir.parent.parent
            yield Slot(
                case_dir.parent.name, case_dir.name,
                int(rep_dir.name.removeprefix("rep")), int(round_dir.name.removeprefix("round")),
            )

    def runs(self) -> Iterator[Slot]:
        """Every finished run."""
        return self._slots("run.json")

    def failures(self) -> Iterator[Slot]:
        """Every slot whose last attempt failed and that has no finished run."""
        return (s for s in self._slots("failed.json") if not self.has_run(s))


def stores(results: Path) -> list[Store]:
    """Every batch in the results folder, by id."""
    return [Store(results, file.parent.name) for file in sorted((results / "batches").glob("*/batch.json"))]
