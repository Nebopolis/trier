import pytest
from trier_review.tools import HunkQueue, hunks

DIFF = """diff --git a/a.py b/a.py
--- a/a.py
+++ b/a.py
@@ -1,3 +1,3 @@
 one
-two
+TWO
 three
@@ -10,2 +10,3 @@ def f():
 ten
+eleven
 twelve
diff --git a/b.py b/b.py
new file mode 100644
--- /dev/null
+++ b/b.py
@@ -0,0 +1,2 @@
+x
+y
diff --git a/gone.py b/gone.py
deleted file mode 100644
--- a/gone.py
+++ /dev/null
@@ -1 +0,0 @@
-bye
"""


def test_hunks_have_unique_ids_head_side_text_and_ranges_and_skip_deleted_files():
    found = hunks(DIFF, "forward")

    assert [(h.path, h.start, h.end) for h in found] == [("a.py", 1, 3), ("a.py", 10, 12), ("b.py", 1, 2)]
    assert len({h.id for h in found}) == 3
    assert found[0].text == "one\nTWO\nthree"
    assert found[2].text == "x\ny"


def test_hunks_reversed_lists_the_last_hunk_first():
    assert [h.path for h in hunks(DIFF, "reversed")] == ["b.py", "a.py", "a.py"]


def test_a_long_hunk_splits_into_consecutive_chunks_with_their_own_ids_and_ranges():
    body = "".join(f"+line {n}\n" for n in range(1, 131))
    diff = f"diff --git a/n.py b/n.py\nnew file mode 100644\n--- /dev/null\n+++ b/n.py\n@@ -0,0 +1,130 @@\n{body}"

    found = hunks(diff, "forward", 60)

    assert [(h.start, h.end) for h in found] == [(1, 60), (61, 120), (121, 130)]
    assert len({h.id for h in found}) == 3
    assert found[1].text.split("\n")[0] == "line 61"
    assert [(h.start, h.end) for h in hunks(diff, "reversed", 60)] == [(121, 130), (61, 120), (1, 60)]


def test_record_rejects_an_unknown_id_and_unrecorded_lists_taken_and_untaken_hunks():
    first, second, third = hunks(DIFF, "forward")
    queue = HunkQueue([first, second, third])
    taken = queue.next()
    queue.next()
    queue.record(first.id, "nothing", [])

    with pytest.raises(ValueError):
        queue.record("nope", "nothing", [])

    assert taken == first
    assert queue.unrecorded() == [second, third]
    assert queue.handed() == {first.id, second.id}


def test_a_queue_takes_only_a_finder_verdict():
    [first, *_] = hunks(DIFF, "forward")
    queue = HunkQueue([first])

    queue.record(first.id, "candidate", ["k"])

    with pytest.raises(ValueError):
        queue.record(first.id, "modeled", [])
    assert queue.recorded() == 1
