"""The trier-review command line."""

import argparse
import asyncio
import os
import subprocess
import sys
from dataclasses import astuple
from datetime import UTC, datetime
from pathlib import Path

import yaml

from . import batches, ci, score
from .agent import ReviewError, Variant
from .cases import Case, Replay, load, rounds
from .runner import SubscriptionPolicy, SystemClock, run
from .store import Store, default_out, stores

COLUMNS = (
    "batch", "variant", "case", "round", "runs", "unscored", "failed", "grade", "recall", "placement", "stale", "noise", "late",
    "stability", "owed", "items", "union_recall", "cand_recall", "cand_union", "read_lines", "read_files", "cost_usd", "turns",
)
BATCH_COLUMNS = ("batch", "commit", "created", "variants", "cases", "repeats", "finished", "failed")


def _jobs(value: str) -> int:
    jobs = int(value)
    if jobs < 1:
        raise argparse.ArgumentTypeError("must be 1 or more")
    return jobs


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="trier-review",
        description="Run trier evaluations and CI pull request reviews.",
    )
    commands = parser.add_subparsers(dest="command", required=True)
    help_by_command = {
        "run": "Run review variants across evaluation cases in a batch.",
        "score": "Score finished runs in a batch with an LLM judge.",
        "report": "Print metric tables and write unlabeled.yaml for scored batches.",
        "batches": "List stored batches with finished and failed run counts.",
    }
    for name, summary in help_by_command.items():
        commands.add_parser(name, help=summary).add_argument(
            "--out", type=Path, default=default_out(), help="Results directory."
        )
    run_args, score_args, report_args = (commands.choices[n] for n in ("run", "score", "report"))
    source = run_args.add_mutually_exclusive_group(required=True)
    source.add_argument("--commit", help="Create a batch from this git revision.")
    source.add_argument("--batch", help="Resume unfinished slots in an existing batch.")
    run_args.add_argument("--name", help="Batch ID for --commit (defaults to UTC timestamp and short SHA).")
    run_args.add_argument("--case", action="append", default=[], help="Case name from evals/ (repeatable; defaults to all).")
    run_args.add_argument("--variant", action="append", default=[], help="Variant name from variants.yaml (repeatable; defaults to all, including stored-batch variants).")
    run_args.add_argument("--repeats", type=int, help="Repeats per variant and case (default: 1).")
    run_args.add_argument("--jobs", type=_jobs, default=1, help="Maximum concurrent runs (default: 1).")
    run_args.add_argument("--dry-run", action="store_true", help="Print the execution plan without running.")
    score_args.add_argument("--batch", required=True, help="Batch ID to score.")
    score_args.add_argument("--jobs", type=_jobs, default=1, help="Maximum concurrent judge calls (default: 1).")
    report_args.add_argument("--batch", action="append", required=True, help="Batch ID to report (repeatable).")
    for sub in (score_args, report_args):
        sub.add_argument("--judge", help="Git revision of the scoring harness (defaults to batch commit).")
        sub.add_argument("--key", help="Git revision of evals/ answer keys (defaults to batch commit).")
    ci_args = commands.add_parser("ci", help="Review the checked-out pull request and write JSON output.")
    ci_args.add_argument("out", type=Path, help="Output JSON file path.")
    return parser


def _plan(store: Store, variants: list[Variant], cases: list[Case]) -> str:
    batch = store.batch()
    repeats = batch.repeats
    chains = len(variants) * repeats
    runs = chains * sum(rounds(c) for c in cases)
    context = repeats * sum(rounds(c) for c in cases) * sum(v.context_model is not None for v in variants)
    judged = chains * sum(rounds(c) if isinstance(c.source, Replay) else len(c.key) for c in cases)
    login = os.environ.get("CLAUDE_CONFIG_DIR", "~/.claude")
    lines = [
        f"batch {store.id} at commit {batch.commit}",
        f"{runs} review runs, {context} context passes and {judged} judge calls, on the login in {login}",
    ]
    lines += [f"  {v.name} on {c.name}: {rounds(c)} rounds x {repeats} repeats" for v in variants for c in cases]
    return "\n".join(lines)


def _grid(header: tuple[str, ...], body: list[list[str]]) -> str:
    widths = [max([len(c), *(len(r[i]) for r in body)]) for i, c in enumerate(header)]
    lines = ["  ".join(v.ljust(w) for v, w in zip(line, widths)) for line in [header, *body]]
    return "\n".join(lines)


def _table(rows: list[score.Row]) -> str:
    def cell(value) -> str:
        return "-" if value is None else f"{value:.2f}" if isinstance(value, float) else str(value)

    body = [[cell(v) for v in astuple(r)] for r in rows]
    return _grid(COLUMNS, body) + ("" if body else "\nno runs matched")


def _batches(results: Path) -> str:
    body = []
    for store in stores(results):
        b = store.batch()
        body.append([
            store.id, b.commit[:12], b.created, str(len(b.variants) or "all"), str(len(b.cases) or "all"), str(b.repeats),
            str(len(list(store.runs()))), str(len(list(store.failures()))),
        ])
    return _grid(BATCH_COLUMNS, body)


def _runs_here(tree: Path) -> bool:
    return Path(__file__).resolve().parents[2] == (tree / "review").resolve()


def _reexec(tree: Path, venv: Path, *args: str) -> None:
    """Run a command with the harness in `tree`, in the environment `venv`, and exit with its status."""
    env = {k: v for k, v in os.environ.items() if k != "VIRTUAL_ENV"} | {"UV_PROJECT_ENVIRONMENT": str(venv)}
    command = ["uv", "run", "--locked", "--project", str(tree / "review"), "trier-review", *args]
    sys.exit(subprocess.run(command, env=env).returncode)


def _execute(store: Store, repo: Path, jobs: int, dry_run: bool) -> None:
    if not _runs_here(store.code):
        args = ["run", "--batch", store.id, "--out", str(store.results), "--jobs", str(jobs)]
        _reexec(store.code, store.root / ".venv", *args, *(["--dry-run"] if dry_run else []))
    variants, cases = batches.inputs(store, repo)
    print(_plan(store, variants, cases))
    if not dry_run:
        asyncio.run(run(cases, variants, store.batch().repeats, store, SubscriptionPolicy(), SystemClock(), jobs))


def _run(parser: argparse.ArgumentParser, args: argparse.Namespace, repo: Path) -> None:
    if args.batch:
        if args.name or args.case or args.variant or args.repeats:
            parser.error("--batch resumes a batch as it was made, so it takes only --out, --jobs and --dry-run")
        store = Store(args.out, args.batch)
    else:
        now = datetime.now(UTC)
        sha = batches.resolve(repo, args.commit)
        store = Store(args.out, args.name or f"{now:%Y%m%d-%H%M}-{sha[:12]}")
        batches.create(store, repo, sha, args.variant, args.case, args.repeats or 1, now)
    _execute(store, repo, args.jobs, args.dry_run)


def _shas(args: argparse.Namespace, store: Store, repo: Path) -> tuple[str, str]:
    """The judge and answer-key commits, each the batch's commit unless named."""
    commit = store.batch().commit
    return tuple(batches.resolve(repo, rev) if rev else commit for rev in (args.judge, args.key))


def _score_set(judge: str, key: str) -> str:
    return f"{judge[:12]}-{key[:12]}"


def _key_cases(store: Store, repo: Path, key: str) -> list[Case]:
    return load(batches.tree(store.results, repo, "keys", key, "evals") / "evals", repo)


def _score_here(store: Store, repo: Path, judge: str, key: str, jobs: int) -> None:
    cases = _key_cases(store, repo, key)
    asyncio.run(score.score_all(store, cases, _score_set(judge, key), SubscriptionPolicy(), SystemClock(), jobs))


def _score(args: argparse.Namespace, repo: Path) -> None:
    store = Store(args.out, args.batch)
    judge, key = _shas(args, store, repo)
    if judge == store.batch().commit:
        tree, venv = store.code, store.root / ".venv"
    else:
        tree = batches.tree(store.results, repo, "judges", judge)
        venv = tree / ".venv"
    if not _runs_here(tree):
        # A judge older than --jobs scores one run at a time, so the flag goes only where it was asked for.
        jobs = ["--jobs", str(args.jobs)] if args.jobs > 1 else []
        _reexec(tree, venv, "score", "--batch", store.id, "--out", str(store.results), "--judge", judge, "--key", key, *jobs)
    _score_here(store, repo, judge, key, args.jobs)


def _report(args: argparse.Namespace, repo: Path) -> None:
    rows, hits = [], []
    for id in args.batch:
        store = Store(args.out, id)
        judge, answer = _shas(args, store, repo)
        key, cases = _score_set(judge, answer), _key_cases(store, repo, answer)
        rows += score.table(store, key, cases)
        for e in score.entry_hits(store, key, cases):
            seen = "" if e.cand_hits is None else f" (candidates {e.cand_hits}/{e.cand_scored})"
            hits.append(f"{id} {e.variant} {e.case} round {e.round} {e.entry} {e.hits}/{e.scored}{seen}")
        labels = {c: [f.model_dump(mode="json") for f in fs] for c, fs in score.unlabeled(store, key, cases).items()}
        unlabeled = store.root / "scores" / key / "unlabeled.yaml"
        unlabeled.parent.mkdir(parents=True, exist_ok=True)
        unlabeled.write_text(yaml.safe_dump(labels, sort_keys=False))
    print("\n".join([_table(rows), *hits]))


def main(argv: list[str] | None = None) -> None:
    """Run the command named by the arguments."""
    parser = _parser()
    args = parser.parse_args(argv)
    if args.command == "ci":
        return ci.main(args.out)
    repo = Path.cwd()
    try:
        if args.command == "run":
            _run(parser, args, repo)
        elif args.command == "score":
            _score(args, repo)
        elif args.command == "report":
            _report(args, repo)
        else:
            print(_batches(args.out))
    except (ReviewError, ValueError, FileExistsError, FileNotFoundError, subprocess.CalledProcessError) as error:
        sys.exit(f"stopped: {error}")
