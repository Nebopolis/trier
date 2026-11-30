"""The review's output type. Its JSON schema is the SDK's output_format, and the same model parses the answer."""

from collections import Counter
from enum import StrEnum
from typing import Annotated, Literal, Self

from pydantic import BaseModel, Field, model_validator
from pydantic.json_schema import GenerateJsonSchema

KEY_PATTERN = r"^[a-z0-9]+(-[a-z0-9]+)*$"


class Kind(StrEnum):
    """How a finding is a problem: it breaks a normal run, breaks a design rule, or is optional."""

    defect = "defect"
    design = "design"
    suggestion = "suggestion"


class Basis(StrEnum):
    """Whether the scenario was run or reasoned from the code."""

    observed = "observed"
    inferred = "inferred"


class Status(StrEnum):
    """A finding's standing against the prior round."""

    new = "new"
    open = "open"


class Site(BaseModel):
    """A place in the code that is evidence for a finding."""

    path: str = Field(description="Path of the file, relative to the checkout root.")
    line: int | None = Field(description="First line of the evidence, or null when it spans the whole file.")
    end_line: int | None = Field(description="Last line of the evidence, or null for a single line.")


class Span(BaseModel):
    """A range of lines: the low and high ends of an estimate."""

    low: int = Field(description="The fewest lines, 0 or more.")
    high: int = Field(description="The most lines, at least low.")

    @model_validator(mode="after")
    def _is_a_range(self) -> Self:
        # Ends given the wrong way round are read in order, so one slip does not cost the whole review.
        self.low, self.high = sorted((self.low, self.high))
        if self.low < 0:
            raise ValueError(f"{self.low} is not a count of lines")
        return self


class Lines(BaseModel):
    """The lines a fix adds and removes in one kind of file."""

    added: Span
    removed: Span


class Size(BaseModel):
    """The estimated size of a fix, counted from the sites it touches."""

    code: Lines = Field(description="Lines of source code, not counting tests, doc comments or blank lines.")
    tests: Lines = Field(description="Lines of tests: test files and Rust `#[cfg(test)]` items.")
    docs: Lines = Field(description="Lines of docs: doc files, such as READMEs and references, and `///` or `//!` comments.")
    sites: str = Field(
        description="The sites the fix touches, counted: each caller of what changes, each test that builds or checks it, each doc that names it, and each new type or module."
    )
    anchor: str | None = Field(
        description="The past change the estimate compares with, as `cargo trier history` lists it: its commit and its lines added and removed. Null when no past change is alike."
    )


class _Common(BaseModel):
    key: str = Field(
        pattern=KEY_PATTERN,
        description="A kebab-case slug that names the concept, not the wording, and stays the same in every round for the same problem. It is unique within the review.",
    )
    title: str = Field(description="One short sentence that states the problem.")
    rule: str = Field(description="The rule from rules.md that the problem breaks, or the goal it fails.")
    sites: list[Site] = Field(min_length=1, description="The evidence, most telling site first.")
    status: Status = Field(description="'open' when the prior round has this problem and it is still present, otherwise 'new'.")


class ActionItem(_Common):
    """A problem the change or code under review introduces, with the work to fix it."""

    section: Literal["action_item"]
    kind: Kind = Field(description="'defect' when a normal run hits it, 'design' when it breaks a design rule, 'suggestion' otherwise.")
    scenario: str = Field(description="What goes wrong and when, in plain words.")
    basis: Basis = Field(description="'observed' only when you ran it and saw it, otherwise 'inferred'.")
    goal: str = Field(description="The end state that fixes the problem.")
    done_when: str = Field(description="A check that a person can run to see the goal is met.")
    proposed_shape: str = Field(description="One way to reach the goal, as a proposal.")
    size: Size = Field(description="The size of the fix, in lines added and removed of each kind of file.")
    depends_on: list[str] = Field(description="Keys of items that must be done first, or an empty list.")


class AlreadyThere(_Common):
    """A problem in code the change did not touch, reported apart so the change is not charged for it."""

    section: Literal["already_there"]
    kind: Kind = Field(description="'defect', 'design' or 'suggestion', as for an action item.")
    scenario: str = Field(description="What goes wrong and when, in plain words.")


class KnownLimit(_Common):
    """A case a normal run does not hit, named with the cost of covering it."""

    section: Literal["known_limit"]
    case: str = Field(description="The case that is not covered.")
    cost: str = Field(description="What covering the case would cost, in lines.")


Finding = Annotated[ActionItem | AlreadyThere | KnownLimit, Field(discriminator="section")]


class Resolved(BaseModel):
    """A problem from the prior round that is gone."""

    key: str = Field(description="The key the prior round gave the problem.")
    how: str = Field(description="What in the code now removes the problem.")


class Review(BaseModel):
    """The whole review of one checkout."""

    verdict: str = Field(description="One or two sentences: whether the work is ready, and the main reason.")
    growth: str = Field(description="Source and test lines before and after the change, counted the same way on both sides, or an empty string for a whole-checkout review.")
    findings: list[Finding] = Field(description="Every finding, ranked with the most important action item first.")
    resolved: list[Resolved] = Field(description="Problems from the prior round that are gone, or an empty list when there is no prior round.")
    not_checked: list[str] = Field(description="What you did not run or read, one short sentence each.")

    @model_validator(mode="after")
    def _keys_are_unique(self) -> Self:
        seen: set[str] = set()
        for finding in self.findings:
            if finding.key in seen:
                raise ValueError(f"two findings share the key {finding.key!r}")
            seen.add(finding.key)
        return self


def pooled(pool: list[Finding]) -> Review:
    """The pool as one review, with a repeated key suffixed (key-2, key-3), since a review's keys are unique."""
    seen: Counter[str] = Counter()
    used: set[str] = set()
    unique = []
    for finding in pool:
        n = seen[finding.key] + 1
        key = finding.key if n == 1 else f"{finding.key}-{n}"
        while key in used:
            n += 1
            key = f"{finding.key}-{n}"
        seen[finding.key] = n
        used.add(key)
        unique.append(finding.model_copy(update={"key": key}))
    return Review(verdict="", growth="", findings=unique, resolved=[], not_checked=[])


class _StrictSchema(GenerateJsonSchema):
    # The CLI's strict JSON Schema check refuses pydantic's `discriminator` keyword; each case's `section` const still tells them apart.
    def tagged_union_schema(self, schema):
        json_schema = super().tagged_union_schema(schema)
        json_schema.pop("discriminator", None)
        return json_schema


def output_schema() -> dict:
    """The JSON schema of Review, in the form the SDK's output_format takes."""
    return Review.model_json_schema(schema_generator=_StrictSchema)
