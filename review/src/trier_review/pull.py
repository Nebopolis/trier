"""What a review of a pull request is given: its tools, bounds and ask."""

import dataclasses

CI_TOOLS = (
    "Skill", "Read", "Glob", "Grep", "Bash(git diff:*)", "Bash(git log:*)", "Bash(git show:*)",
    "Bash(cargo trier:*)", "Bash(cargo clippy:*)",
)
MAX_TURNS = 80
TIMEOUT_S = 40 * 60  # Per call; the CI job's timeout covers the finds, which run at once, and then the winnow.


@dataclasses.dataclass(frozen=True)
class PullRequest:
    """The parts of a pull request that the review's ask names."""

    number: int
    title: str
    body: str


def ask_for(pull: PullRequest) -> str:
    """The ask that CI gives the review of a pull request."""
    return (
        f"Review pull request #{pull.number} as a change. `cargo trier` is installed.\n\n"
        f"Title: {pull.title}\n\nDescription:\n{pull.body}"
    )
