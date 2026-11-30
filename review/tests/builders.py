"""Small builders for reviews, shared by the tests."""

from trier_review.cases import LedgerEntry
from trier_review.findings import ActionItem, AlreadyThere, Basis, Kind, Lines, Review, Site, Size, Span, Status


def entry(key: str, real: bool = True, present: set[int] = frozenset({0})) -> LedgerEntry:
    return LedgerEntry(
        key=key, title=key, kind=Kind.defect, section="action_item", real=real, files=("a.py",),
        present=frozenset(present),
    )


def site(path: str = "a.py", line: int | None = 1) -> Site:
    return Site(path=path, line=line, end_line=None)


def lines(added: tuple[int, int] = (0, 0), removed: tuple[int, int] = (0, 0)) -> Lines:
    return Lines(added=Span(low=added[0], high=added[1]), removed=Span(low=removed[0], high=removed[1]))


def size(code: Lines | None = None, tests: Lines | None = None) -> Size:
    return Size(
        code=code or lines((3, 3), (1, 1)), tests=tests or lines(), docs=lines(), sites="One caller.", anchor=None,
    )


def item(key: str = "one", sites: list[Site] | None = None, kind: Kind = Kind.defect) -> ActionItem:
    return ActionItem(
        key=key, title=f"Title of {key}", rule="Errors", sites=sites or [site()], status=Status.new,
        section="action_item", kind=kind, scenario="It breaks.", basis=Basis.inferred, goal="It works.",
        done_when="The test passes.", proposed_shape="Use the owner.", size=size(), depends_on=[],
    )


def there(key: str = "old") -> AlreadyThere:
    return AlreadyThere(
        key=key, title=f"Title of {key}", rule="Edges", sites=[site("b.py", 4)], status=Status.new,
        section="already_there", kind=Kind.design, scenario="It was broken before.",
    )


def review(*findings) -> Review:
    return Review(verdict="Not ready.", growth="", findings=list(findings), resolved=[], not_checked=[])
