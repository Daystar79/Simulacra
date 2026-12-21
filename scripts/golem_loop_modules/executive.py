"""Opt-in executive decisions. The host keeps the receipt outside the model prompt."""
from __future__ import annotations

import json
from typing import Protocol, TypedDict

from golem_loop_modules import projection
from golem_loop_modules.db import parse_decision_packet


class Capabilities(TypedDict, total=False):
    max_request_bytes: int
    split_cache: bool
    format_retries: int


class ExecutiveHost(Protocol):
    capabilities: Capabilities

    def __call__(self, perception: dict) -> dict | str: ...


class Receipt(TypedDict):
    version: int
    id: str
    nonce: str


def size(value):
    return len(json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))


# Keep binding, telemetry and protocol instructions out of generated text.
REQUIRED = (
    "identity_anchor", "voice_contract", "dialect", "scene_time", "emotions",
    "activity", "behavior_context", "reading", "dream_opportunity", "waking_dream",
    "current_goals", "motivations", "initiative", "impulse", "voice_guidance", "body_echo",
)
ADVISORY = (
    "relationship_state", "situational_expectations", "maintenance_needs",
    "incentives", "expectations", "conversation_intent", "learned",
    "reading_shelf", "notebook_page", "goal_evidence", "motivation_evidence",
)
CHOICES = frozenset({
    "presentation", "says", "does", "feels", "silence", "body_check", "activity",
    "appraisal", "experience", "goal_events", "motivation_events", "plans", "remember",
    "learning", "need_deferral", "dialect", "dream", "notebook", "behavior", "action", "outcome",
})


def perception(request, *, split=False, budget=8192, retry=False):
    """Select one bounded view of the stored tick without mutating it."""
    if type(budget) is not int or budget <= 0:
        raise ValueError("max_request_bytes must be positive")
    context = projection.decision_context(request)
    tiers = context["packet_tiers"]
    view = {k: context[k] for k in REQUIRED if k in context}
    view["event"] = {k: v for k, v in context["event"].items() if k not in ("id", "character_id")}
    view["constraints"] = tiers["must_respect"]
    view["attention"] = tiers["situational"]
    if request.get("prior_feeling"):
        view["attention"]["prior_feeling"] = request["prior_feeling"]
    if "identity_anchor" not in view:
        raise ValueError("Executive perception requires an identity anchor")
    view["body"] = {k: v for k, v in context["body"].items()
                    if k not in ("somatic_map", "somatic_telemetry", "cognitive_regime")}
    view["response"] = (
        'Return one JSON object. Use says for speech, does for visible action, feels for private '
        'feeling or silence:true for intentional silence. Report body_check only for known channels. '
        'Use activity for timed actions and need_deferral for deferred urgent needs.'
    )
    if request["event"].get("trigger") == "behavior_timer":
        view["response"] = ("Choose behavior from behavior_context. Use behavior.choice and an "
                            "authorized branch. No direct reply. Use activity or need_deferral for urgent needs.")
    if retry:
        view["response"] += " Previous format invalid. Return one complete choice without IDs or extra text."
    # Serialize the actual shape, including the split envelope. Greedily retain
    # high-value cues before older conversation or weak matches.
    result = projection.prompt_cache_split(view) if split else view
    target = result["dynamic_turn"] if split else view
    remaining = budget - size(result)
    if remaining < 0:
        raise ValueError("Mandatory perception exceeds max_request_bytes")

    def offer(key, value):
        nonlocal remaining
        if not value:
            return False
        # The target already contains event. A new member costs its key,
        # colon, value and one comma. Replacing an array changes only its value.
        cost = size(value) - size(target[key]) if key in target else size(key) + 2 + size(value)
        if cost > remaining:
            return False
        target[key] = value
        remaining -= cost
        return True

    recent = context.get("recent", [])
    if recent and not offer("recent", recent[-2:]):
        offer("recent", recent[-1:])
    focus = view["attention"].get("most_relevant", {})
    seen = {focus.get("id")} if focus.get("source") == "memory" else set()
    for item in tiers["advisory"].get("weak_memories", []):
        if item.get("id") and item["id"] in seen:
            continue
        if offer("memories", [*target.get("memories", []), item]):
            seen.add(item.get("id"))
    for key in ADVISORY:
        offer(key, context.get(key))
    return result


def decide(host: ExecutiveHost, request, owner, *, split, budget):
    """Retry only packet format failures before entering the resolver."""
    caps = getattr(host, "capabilities", {})
    limit = caps.get("max_request_bytes", budget)
    retries = caps.get("format_retries", 0)
    if type(limit) is not int or type(budget) is not int or type(retries) is not int or retries not in range(3):
        raise ValueError("Expected integer byte limits and zero to two format retries")
    for attempt in range(retries + 1):
        view = perception(request, split=split or caps.get("split_cache", False),
                          budget=min(limit, budget), retry=attempt > 0)
        raw = host(view)
        try:
            return normalize(raw, request["executive_receipt"], owner)
        except ValueError:
            if attempt == retries:
                raise


def normalize(packet, receipt: Receipt, owner):
    """Attach trusted identity only after decoding an untrusted choice."""
    choice = parse_decision_packet(packet)
    if set(choice) == {"decision"} and isinstance(choice["decision"], dict):
        choice = choice["decision"]
    if "reply" in choice:
        if "says" in choice:
            raise ValueError("Conflicting speech fields")
        choice["says"] = choice.pop("reply")
    if not choice or choice.keys() - CHOICES:
        raise ValueError("Empty decision or unsupported executive fields")
    if "presentation" in choice:
        nested = choice.pop("presentation")
        if not isinstance(nested, dict) or not nested or nested.keys() - {"says", "does", "feels"}:
            raise ValueError("Invalid presentation")
        if choice.keys() & {"says", "does", "feels"}:
            raise ValueError("Conflicting presentation")
        choice.update(nested)
    for key in ("says", "does", "feels", "action", "outcome"):
        if key in choice and (not isinstance(choice[key], str) or not choice[key].strip()):
            raise ValueError(f"Expected nonempty {key} text")
    if "silence" in choice and (choice["silence"] is not True or "says" in choice):
        raise ValueError("Conflicting or invalid silence")
    public = {k: choice.pop(k) for k in ("does", "says") if k in choice}
    if public:
        choice["presentation"] = public
    if "behavior" in choice and (public or choice.get("silence")):
        raise ValueError("Keep outbound behavior separate from public presentation")
    if not (public or choice.get("silence") or any(choice.get(k) for k in
            ("action", "behavior", "activity", "plans", "dream", "notebook", "need_deferral",
             "goal_events", "motivation_events", "learning", "remember", "experience", "appraisal"))):
        raise ValueError("Expected a choice or explicit silence")
    choice["id"] = receipt["id"]
    if owner:
        choice["character_id"] = owner
    return choice


def sparse_body(decision, *, meal, slept):
    report = decision.get("body_check", {})
    if not isinstance(report, dict) or report.keys() - {"ate", "slept", "sensation"}:
        raise ValueError("Invalid body report")
    for key in ("ate", "slept"):
        if key in report and type(report[key]) is not bool:
            raise ValueError(f"body_check.{key} must be boolean")
    if "sensation" in report and report["sensation"] not in ("felt", "none"):
        raise ValueError("Invalid sensation report")
    if slept and report.get("slept") is False:
        raise ValueError("Sleep report contradicts the tick")
    # Keep explicit reports in the decision. Derived evidence stays in the
    # request alongside its source and never fills an unknown with a denial.
    verified = {k: True for k, value in (("ate", meal), ("slept", slept)) if value}
    return {key: report.get(key, verified.get(key)) for key in ("ate", "slept", "sensation")}


def quiet_idle(config, request):
    """Coalesce only repeated, uneventful timer ticks. Periodically reconsider."""
    previous = config.pop("idle_attention", None)
    if any(request.get(key) for key in (
            "pressing_needs", "dream_opportunity", "waking_dream", "reading", "activity",
            "recalled_memories", "sensory_memory_cues", "behavior_context",
            "goal_updates", "body_echo")):
        return False
    context = projection.decision_context(request)
    body = context["body"]
    if (body.get("cognitive_regime", "deliberative") != "deliberative"
            or context.get("current_cues") or body.get("involuntary_response")):
        return False
    signature = {k: context.get(k) for k in (
        "winning_drive", "arbitration_status", "impulse", "current_goals", "motivations",
        "emotions", "mask", "initiative", "body",
    )}
    residue = request.get("decision_residue") or {}
    if (previous and previous.get("silent") and previous["signature"] == signature
            and previous["skipped"] < 3 and residue.get("event_id") in (None, previous["id"])):
        previous["skipped"] += 1
        config["idle_attention"] = previous
        return True
    config["idle_attention"] = {"signature": signature, "skipped": 0, "id": request["event"]["id"]}
    return False
