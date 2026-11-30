import subprocess

from trier_review.diff import parse, touches_code, touches_docs, tree_diff


def _git(cwd, *args):
    subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", *args], cwd=cwd, check=True, capture_output=True
    )


def test_the_tree_diff_after_a_rebase_shows_the_upstream_change_and_not_the_branchs_own_work(tmp_path):
    _git(tmp_path, "init", "-q", "-b", "main")
    (tmp_path / "base.txt").write_text("base\n")
    _git(tmp_path, "add", "."), _git(tmp_path, "commit", "-qm", "base")
    _git(tmp_path, "switch", "-qc", "branch")
    (tmp_path / "mine.txt").write_text("mine\n")
    _git(tmp_path, "add", "."), _git(tmp_path, "commit", "-qm", "mine")
    old = subprocess.run(["git", "rev-parse", "HEAD"], cwd=tmp_path, capture_output=True, text=True, check=True).stdout.strip()
    _git(tmp_path, "switch", "-q", "main")
    (tmp_path / "upstream.txt").write_text("upstream\n")
    _git(tmp_path, "add", "."), _git(tmp_path, "commit", "-qm", "upstream")
    _git(tmp_path, "switch", "-q", "branch")
    _git(tmp_path, "rebase", "-q", "main")

    shown = tree_diff(tmp_path, old, "HEAD", 3)

    assert "upstream.txt" in shown and "mine.txt" not in shown

DIFF = """diff --git a/a.py b/a.py
--- a/a.py
+++ b/a.py
@@ -3 +3,2 @@ def f():
-old
+new one
+new two
@@ -10,2 +11,0 @@
-gone
-gone too
diff --git a/b.py b/b.py
--- a/b.py
+++ b/b.py
@@ -0,0 +1 @@
+added
"""


def test_shows_added_lines_only():
    changed = parse(DIFF)
    assert changed.shows("a.py", 3) and changed.shows("a.py", 4)
    assert changed.shows("b.py", 1)
    assert not changed.shows("a.py", 2)
    assert not changed.shows("a.py", 11)
    assert not changed.shows("c.py", 3)


def _change(path: str, *body: str) -> str:
    return f"diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,3 +1,3 @@\n" + "\n".join(body) + "\n"


def test_code_and_docs_are_told_from_the_files_a_diff_changes_and_the_comment_lines_it_edits():
    docs = _change("docs/guide.py", "-old", "+new") + _change("README.md", "+text")
    code = _change("a.py", " x = 1", "-y = 2", "+y = 3")
    comment = _change("a.py", " x = 1", "-# old note", "+# new note")
    docstring = _change("a.py", ' """Say it.', "-old words", "+new words", ' """')

    assert touches_docs(docs) and not touches_code(docs)
    assert touches_code(code) and not touches_docs(code)
    assert touches_code(comment) and touches_docs(comment)
    assert touches_docs(docstring)
