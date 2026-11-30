import pytest
from pydantic import ValidationError
from trier_review.findings import ActionItem, KnownLimit, Review, output_schema

ANSWER = {
    "verdict": "Not ready.",
    "growth": "Source 333 to 357 lines.",
    "findings": [
        {
            "section": "action_item", "key": "retry-forever", "title": "An unset max_attempts retries forever",
            "rule": "Edges", "sites": [{"path": "config.go", "line": 94, "end_line": 102}], "status": "new",
            "kind": "defect", "scenario": "The loop never ends.", "basis": "observed", "goal": "Default to 3.",
            "done_when": "Parsing gives 3.", "proposed_shape": "Apply it in endpoint().", "depends_on": [],
            "size": {
                "code": {"added": {"low": 6, "high": 10}, "removed": {"low": 1, "high": 1}},
                "tests": {"added": {"low": 3, "high": 6}, "removed": {"low": 0, "high": 0}},
                "docs": {"added": {"low": 0, "high": 0}, "removed": {"low": 0, "high": 0}},
                "sites": "endpoint() and its one test.", "anchor": None,
            },
        },
        {
            "section": "known_limit", "key": "stale-timestamp", "title": "Retries keep the first timestamp",
            "rule": "Growth", "sites": [{"path": "deliver.go", "line": None, "end_line": None}], "status": "open",
            "case": "A receiver rejects old timestamps.", "cost": "2 lines",
        },
    ],
    "resolved": [{"key": "old-problem", "how": "Removed."}],
    "not_checked": ["Redirects."],
}


def test_structured_output_parses_to_a_review_with_each_section_typed():
    review = Review.model_validate(ANSWER)
    assert isinstance(review.findings[0], ActionItem)
    assert isinstance(review.findings[1], KnownLimit)


def test_a_review_with_a_repeated_key_fails_to_parse_naming_the_key():
    twin = {**ANSWER["findings"][1], "key": "retry-forever"}
    with pytest.raises(ValidationError, match="retry-forever"):
        Review.model_validate({**ANSWER, "findings": [ANSWER["findings"][0], twin]})


def test_a_size_whose_ends_are_the_wrong_way_round_reads_in_order():
    item = ANSWER["findings"][0]
    turned = {**item["size"], "code": {**item["size"]["code"], "added": {"low": 10, "high": 6}}}
    review = Review.model_validate({**ANSWER, "findings": [{**item, "size": turned}]})
    added = review.findings[0].size.code.added
    assert (added.low, added.high) == (6, 10)


def test_output_schema_names_the_three_sections():
    schema = output_schema()
    assert schema["type"] == "object"
    sections = {d["properties"]["section"]["const"] for d in schema["$defs"].values() if "section" in d.get("properties", {})}
    assert sections == {"action_item", "already_there", "known_limit"}
