"""Making a batch from a commit, and reading what a batch or an answer key holds."""

import io
import shutil
import subprocess
import tarfile
from datetime import datetime
from pathlib import Path

import yaml
from claude_agent_sdk import AgentDefinition

from .agent import Planner, Variant
from .cases import Case, load
from .pipeline import PipelineVariant, check_fallback, load_focuses, parse_passes
from .store import Batch, Store

EXTRA_KEYS = {"tools", "note", "max_turns", "timeout_minutes", "agents", "plugins"}


def _agent(spec: dict) -> AgentDefinition:
    return AgentDefinition(
        description=spec["description"], prompt=spec["prompt"], model=spec.get("model"), tools=list(spec.get("tools", ())),
        maxTurns=spec.get("max_turns"), skills=["trier"],
    )


def _git(repo: Path, *args: str) -> bytes:
    return subprocess.run(["git", *args], cwd=repo, stdout=subprocess.PIPE, check=True).stdout


def resolve(repo: Path, rev: str) -> str:
    """The full sha of a revision in the repository."""
    return _git(repo, "rev-parse", "--verify", f"{rev}^{{commit}}").decode().strip()


def _archive(repo: Path, sha: str, into: Path, *paths: str) -> None:
    # An archive made inside a subfolder holds only that folder, so it is made from the top.
    top = Path(_git(repo, "rev-parse", "--show-toplevel").decode().strip())
    tarball = _git(top, "archive", "--format=tar", sha, *paths)
    part = into.with_name(into.name + ".part")
    shutil.rmtree(part, ignore_errors=True)
    with tarfile.open(fileobj=io.BytesIO(tarball)) as tar:
        tar.extractall(part, filter="data")
    part.replace(into)


def tree(results: Path, repo: Path, kind: str, sha: str, *paths: str) -> Path:
    """The folder `kind` (keys or judges) holds for a commit, taken from the repository once."""
    folder = results / kind / sha[:12]
    if not folder.exists():
        _archive(repo, sha, folder, *paths)
    return folder


def _planner(v: dict) -> Planner | None:
    """The variant's `planner` block, which makes the variant one the planner may name."""
    if "planner" not in v:
        return None
    block = v["planner"]
    if not isinstance(block, dict) or not isinstance(block.get("cost_usd"), (int, float)) or isinstance(block["cost_usd"], bool) or block["cost_usd"] <= 0:
        raise ValueError(f"variant {v['name']}: a planner block needs a cost_usd above 0")
    return Planner(float(block["cost_usd"]), block.get("recall"), block.get("clean_items"), block.get("cases", 0), block.get("note", ""))


def load_variants(defs: list[dict], code: Path) -> list[Variant]:
    """Read the variant definitions. Every variant uses the plugin in `code`."""
    variants: list[Variant] = []
    for v in defs:
        args = (v["name"], v["model"], v.get("effort"), v.get("context_model"), code)
        planner = _planner(v)
        if "passes" in v:
            if extra := sorted(EXTRA_KEYS & v.keys()):
                raise ValueError(f"variant {v['name']}: a pipeline variant takes none of {', '.join(extra)}")
            parallel = v.get("parallel", False)
            fallback = v.get("fallback", [])
            focuses = load_focuses(code) if any("focus" in p for p in (*v["passes"], *fallback)) else None
            # A plan pass with no model of its own takes the variant's context model.
            raw = [{"model": v["context_model"], **p} if p.get("kind") == "plan" and "context_model" in v else p for p in v["passes"]]
            passes = parse_passes(v["name"], raw, parallel, focuses)
            held = parse_passes(v["name"], fallback, parallel, focuses) if fallback else ()
            check_fallback(v["name"], passes, held)
            variants.append(PipelineVariant(*args, passes, parallel=parallel, fallback=held, planner=planner))
            continue
        agents = {name: _agent(spec) for name, spec in v.get("agents", {}).items()}
        variants.append(Variant(
            *args,
            plugins=tuple(Path(p).expanduser() for p in v.get("plugins", ())),
            agents=agents,
            tools=(*v.get("tools", ()), *(("Agent",) if agents else ())),
            note=v.get("note", ""),
            max_turns=v.get("max_turns"),
            timeout_s=v["timeout_minutes"] * 60 if "timeout_minutes" in v else None,
            planner=planner,
        ))
    return variants


def _named[T](found: list[T], names: list[str], name, what: str) -> list[T]:
    known = [name(f) for f in found]
    unknown = [n for n in names if n not in known]
    if unknown:
        raise ValueError(f"unknown {what} {', '.join(unknown)}; the batch's code has {', '.join(known)}")
    return [f for f in found if not names or name(f) in names]


def inputs(store: Store, repo: Path) -> tuple[list[Variant], list[Case]]:
    """The variants and cases a batch runs, read from its code. A batch with no runs whose inputs do not load is removed."""
    batch = store.batch()
    try:
        defs = yaml.safe_load((store.code / "review" / "variants.yaml").read_text())
        variants = load_variants(_named(defs, batch.variants, lambda v: v["name"], "variant"), store.code)
        return variants, _named(load(store.code / "evals", repo), batch.cases, lambda c: c.name, "case")
    except Exception:
        if not (store.root / "runs").exists():
            shutil.rmtree(store.root)
        raise


def create(
    store: Store, repo: Path, sha: str, variants: list[str], cases: list[str], repeats: int, created: datetime
) -> None:
    """Make the batch's folder with the commit's tree and its record. The names are checked later, by the batch's own code."""
    store.root.mkdir(parents=True)
    try:
        _archive(repo, sha, store.code)
        store.write_batch(Batch(sha, created.isoformat(), repeats, variants, cases))
    except Exception:
        shutil.rmtree(store.root)
        raise
