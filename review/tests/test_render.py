import pytest
from builders import item, lines, review, site, size, there
from trier_review.agent import Failures
from trier_review.diff import parse
from trier_review.render import COMMENT_LIMIT, comment, inline, read_report

CHANGED = parse("+++ b/b.py\n@@ -0,0 +5 @@\n+x\n")


def test_a_block_cut_short_does_not_decode():
    text = comment(review(item()), head="abc")
    cut = text.rsplit(" -->", 1)[0][:-40] + " -->"

    with pytest.raises(ValueError):
        read_report(cut)


def test_inline_uses_the_first_site_the_diff_shows():
    found = inline(review(item(sites=[site("a.py", 1), site("b.py", 5)])), CHANGED)
    assert [(c.path, c.line) for c in found] == [("b.py", 5)]


def test_item_with_no_changed_site_gets_no_inline_comment_but_stays_in_the_comment():
    r = review(item(sites=[site("a.py", 1)]))
    assert inline(r, CHANGED) == []
    assert "Title of one" in comment(r)


def test_a_run_that_went_on_without_finds_or_rulings_says_its_review_is_partial_and_a_whole_one_does_not():
    r = review(item())

    text = comment(r, Failures(("find-2",), 3))

    assert text.splitlines()[0] == "**Partial review:** 1 find pass(es) gave no answer (find-2) and 3 candidate(s) went unruled and are kept as found."
    assert comment(r, Failures((), 2)).splitlines()[0] == "**Partial review:** 2 candidate(s) went unruled and are kept as found."
    assert comment(r, Failures()) == comment(r)
    assert "Partial" not in comment(r)


def test_size_column_shows_ranges_and_only_the_kinds_a_fix_touches():
    one = item()
    one.size = size(code=lines((20, 40), (5, 5)), tests=lines((10, 20), (0, 0)))
    assert "| code +20-40/-5, tests +10-20/-0 |" in comment(review(one))


def test_comment_starts_with_the_verdict_and_collapses_the_other_sections():
    text = comment(review(item(), there()))
    assert text.splitlines()[0] == "Not ready."
    assert "<details><summary>Already there</summary>" in text
    assert "Known limits" not in text


def test_the_report_carries_the_review_head_and_failures_for_the_next_run_to_read():
    r = review(item(), there())
    failures = Failures(("find-2",), 3)

    assert read_report(comment(r, failures, head="abc123")) == ("abc123", r, failures)
    assert read_report(comment(r, head="abc123") + "\n") == ("abc123", r, Failures())


def test_a_report_too_long_for_the_block_leaves_it_out_and_says_so(capsys):
    r = review(item())
    r.verdict = "x" * COMMENT_LIMIT

    text = comment(r, head="abc")

    assert "trier-review:v1" not in text
    assert "too long" in capsys.readouterr().err
