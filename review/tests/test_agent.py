import asyncio
import json
from pathlib import Path

import pytest
from claude_agent_sdk import AssistantMessage, ClaudeAgentOptions, RateLimitEvent, RateLimitInfo, SystemMessage, ToolUseBlock
from pydantic import BaseModel

from builders import review as a_review
from trier_review import agent
from trier_review.agent import AuthNotAllowed, NoReview, Request, Usage, WouldSpendCredits, ask
from trier_review.batches import load_variants
from trier_review.runner import SubscriptionPolicy


class Answer(BaseModel):
    text: str


def ask_with(*messages):
    async def query(prompt, options):
        for message in messages:
            yield message

    return asyncio.run(ask("p", ClaudeAgentOptions(), Answer, SubscriptionPolicy(), 5, query_fn=query))


def test_an_api_key_ends_the_call_under_the_subscription_policy():
    with pytest.raises(AuthNotAllowed):
        ask_with(SystemMessage("init", {"apiKeySource": "ANTHROPIC_API_KEY"}))


def test_a_rejected_limit_with_overage_allowed_ends_the_call():
    info = RateLimitInfo("rejected", overage_status="allowed")

    with pytest.raises(WouldSpendCredits):
        ask_with(RateLimitEvent(info, "u", "s"))


def _plugin(path):
    (path / ".claude-plugin").mkdir(parents=True)
    (path / "skills").mkdir()
    (path / "hooks").mkdir()
    return path


def test_a_variant_s_plugins_tools_note_and_bounds_reach_the_review_pass(tmp_path, monkeypatch):
    asked = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        asked.append((prompt, options, timeout_s))
        return a_review(), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    [variant] = load_variants([{
        "name": "v", "model": "m", "plugins": [str(_plugin(tmp_path / "extra"))], "tools": ["Write"],
        "note": "Model it under {inputs}/design.", "max_turns": 300, "timeout_minutes": 2,
    }], _plugin(tmp_path / "own"))
    request = Request(tmp_path, None, "ask", None, ("Read",), 80, 60)

    asyncio.run(agent.review(request, variant, None, tmp_path / "work", tmp_path / "t"))
    [(prompt, options, timeout_s)] = asked

    assert prompt.startswith(f"ask\n\nModel it under {tmp_path / 'work' / 'inputs'}/design.")
    assert options.allowed_tools == ["Read", "Write"]
    assert (options.max_turns, timeout_s) == (300, 120)
    loaded = [Path(p["path"]) for p in options.plugins]
    assert [p.name for p in loaded] == ["plugin", "plugin-1"]
    assert not (loaded[1] / "hooks").exists()


def test_a_pipeline_variant_with_review_pass_extras_is_rejected(tmp_path):
    passes = [{"kind": "find", "model": "m"}, {"kind": "verify", "model": "m"}]

    with pytest.raises(ValueError, match="tools"):
        load_variants([{"name": "v", "model": "m", "passes": passes, "tools": ["Write"]}], tmp_path)


def _asked_options(monkeypatch):
    asked = []

    async def fake_ask(prompt, options, model, policy, timeout_s, transcript=None, label="", query_fn=None):
        asked.append(options)
        return a_review(), Usage("m", 0, 1, 0, "none")

    monkeypatch.setattr(agent, "ask", fake_ask)
    return asked


def test_a_variant_with_agents_gives_its_review_pass_the_agent_tool_the_definitions_and_the_capture_hook(tmp_path, monkeypatch):
    asked = _asked_options(monkeypatch)
    [variant] = load_variants([{
        "name": "v", "model": "m", "tools": ["Read"],
        "agents": {"reader": {"description": "d", "prompt": "p", "model": "s", "tools": ["Read"], "max_turns": 7}},
    }], _plugin(tmp_path / "own"))
    request = Request(tmp_path, None, "ask", None, ("Glob",), 80, 60)

    asyncio.run(agent.review(request, variant, None, tmp_path / "work", tmp_path / "t"))
    [options] = asked

    assert options.allowed_tools == ["Glob", "Read", "Agent"]
    reader = options.agents["reader"]
    assert (reader.description, reader.prompt, reader.model, reader.tools, reader.maxTurns, reader.skills) == (
        "d", "p", "s", ["Read"], 7, ["trier"]
    )
    assert not options.forward_subagent_text
    assert list(options.hooks) == ["SubagentStop"]


def test_a_variant_without_agents_has_no_agent_tool_and_no_hook(tmp_path, monkeypatch):
    asked = _asked_options(monkeypatch)
    [variant] = load_variants([{"name": "v", "model": "m"}], _plugin(tmp_path / "own"))
    request = Request(tmp_path, None, "ask", None, ("Read",), 80, 60)

    asyncio.run(agent.review(request, variant, None, tmp_path / "work", tmp_path / "t"))
    [options] = asked

    assert (options.allowed_tools, options.agents, options.hooks) == (["Read"], None, None)


def test_a_tool_line_carries_its_id_and_its_parent(tmp_path):
    message = AssistantMessage([ToolUseBlock("toolu_2", "Read", {"file_path": "a"})], "m", parent_tool_use_id="toolu_1")
    transcript = tmp_path / "t.jsonl"

    async def query(prompt, options):
        yield message

    with pytest.raises(NoReview):
        asyncio.run(ask("p", ClaudeAgentOptions(), Answer, SubscriptionPolicy(), 5, transcript, "review", query))

    assert json.loads(transcript.read_text()) == {
        "pass": "review", "tool": "Read", "input": {"file_path": "a"}, "id": "toolu_2", "parent": "toolu_1"
    }


def test_the_subagent_stop_hook_saves_the_subagent_transcript_and_notes_it(tmp_path):
    source = tmp_path / "source.jsonl"
    source.write_text("{}\n")
    transcript = tmp_path / "t.jsonl"
    [matcher] = agent.subagent_capture(tmp_path / "artifacts", transcript, "review")["SubagentStop"]
    stop = {"agent_id": "a1", "agent_transcript_path": str(source), "agent_type": "reader", "last_assistant_message": "done"}

    assert asyncio.run(matcher.hooks[0](stop, None, {"signal": None})) == {}

    assert (tmp_path / "artifacts" / "subagents" / "a1.jsonl").read_text() == "{}\n"
    assert json.loads(transcript.read_text()) == {"pass": "review", "subagent": "a1", "type": "reader", "last": "done"}
