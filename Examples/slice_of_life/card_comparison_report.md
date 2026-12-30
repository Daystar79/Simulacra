# Noor Bell: full-card versus minimal fixture

This is an original synthetic character, not a production persona or private character record. The original minimal-card 30-turn example remains unchanged as an integration fixture.

## Card

[noor_bell.yaml](noor_bell.yaml) uses all fields in the public character template and the current runtime defaults at revision `76500b9e845ee1632ebe208e599dd38d16f93b7c`. It authors Realm II Form with VI and VII latents, a named bias/gift, voice and defense, cultural background, skills, relationships, goals and incentives. It retains the earlier test's custom awake hunger rate of 6 units/hour and the same character ID for matched, isolated comparisons. The other authored attributes are hypothetical design choices, not observed life facts. Empty private-preference fields are intentional.

## Matched deterministic fixture

Run from this directory with the Python requirements installed:

```bash
python compare_cards.py /path/to/Simulacra --output card_comparison.json
```

Same 30 environmental observations, fixed clock, initial body, runtime revision and scripted host decisions. The card changes as a bundle; this is not a single-field ablation. Both conditions completed 30 events and passed validation of all 30 live snapshots against the psychosomatic schema. The original harness assertions for identity continuity, hunger deferral, remembered deadline and goal state passed.

| Measurement | Minimal | Full |
| --- | ---: | ---: |
| Resolved events | 30 | 30 |
| Identity fields on first turn | 10 | 17 |
| Voice contract fields on first turn | 3 | 15 |
| Mean raw request bytes | 19,994 | 25,097 |
| Mean projection bytes | 13,949 | 20,309 |
| Mean cacheable prefix bytes | 1,936 | 7,908 |
| Mean dynamic suffix bytes | 12,014 | 12,402 |
| Final SQLite file bytes | 782,336 | 937,984 |

The dynamic serialized suffix grew 3.23%; the prefix grew more. These are compact UTF-8 JSON sizes, not measured model tokens, network traffic, cache hit rates, or billed costs. Prefix content varied five times in each condition. Database file size does not measure disk writes or transaction throughput. See [card_comparison.json](card_comparison.json).

## Same-request voice validation

The actual full-card turn-8 incoming request was supplied to the voice validator with both cards:

| Reply | Minimal | Full |
| --- | --- | --- |
| Certainly. I'll get it done. | Allowed | voice_forbidden_opener |
| Thank you for your patience. | Allowed | voice_forbidden_phrase |
| My bandwidth is low and I need to calibrate my parameters. | Allowed | technical_dialect_bleed |
| No. Not till both brakes work. | Allowed | Allowed |

This isolates the validator check and does not imply an LLM would generate any of those exact replies. The full card constrains permitted output as well as supplying context. 57 focused existing tests (voice enforcement, realm psychology, relationship memory) also passed on the pinned runtime.

## Independent contextual-agent runs

Two agents separately acted as hosts, receiving the actual pending decision context before choosing each decision. Both received the same 30 observations and clock; neither used the original scripted actions. The autonomous behavior timer was disabled to match the first experiment; scheduled quiet wakes still occurred. Agents retained their conversation histories; therefore retrieval is observable but its causal necessity is not established. The driver displays full first context and subsequently changed/high-salience fields (the underlying projection is stored locally); both agents had access to the card and their earlier turns. This is not a blinded trial or an evaluation of Icarus.

| Measurement | Minimal card agent | Full card agent |
| --- | ---: | ---: |
| Resolved events | 30 | 30 |
| Rejected decisions | 0 | 0 |
| Identity checks passed | 30 | 30 |
| Quiet wakes | 3 | 3 |
| Goals completed | 2 | 2 |
| Meals/snacks accepted | 4 | 4 |
| Turns with explicit sleep-debt deferrals | 6 | 1 |
| Accepted body-feedback warnings | 1 | 2 |
| Scheduled future sleep completion | 1 | 1 |
| Mean projected bytes | 14,613 | 21,299 |
| Mean dynamic bytes | 12,655 | 13,371 |
| SQLite file bytes | 835,584 | 1,040,384 |

Both agents refused a rushed unsafe handoff, recalled the commitment, ate on the 12:30 quiet wake, completed the repair and reading goals, and initiated eight hours of sleep at the endpoint. The scheduled overnight event lies outside the observation window and is not a failure. The full-card run packed a sandwich and an apple at breakfast, later used both, recorded a distinct completed-brake-test memory, and specified the completed test's time on the pickup reply. The minimal card also supported appropriate planning and coherent behavior. One run per condition cannot establish superiority, causal effects of card detail on outcomes, or performance of a smaller model.

The full-card agent at turn 20: “Yep, both brakes passed at two. It's ready now. Come by before your shift.” The minimal-card agent: “Yes. Both brakes are working properly now. Come and get it whenever you are ready. You will make your shift.” These are individual outputs, not statistical comparisons.

### Reproduction

- [Full card](noor_bell.yaml), [minimal agent card](agent_host/minimal_card.yaml)
- [Full contextual-agent decisions](agent_host/full_trace.json), [minimal contextual-agent decisions](agent_host/minimal_trace.json)
- [Sequential driver](agent_host/driver.py), [packet replay verifier](agent_host/replay_packets.py)

Run `python agent_host/replay_packets.py /path/to/Simulacra`. The saved packets are replayed in fresh temporary databases. Both runs reproduced the measured hunger, recorded deferrals, recall IDs, goal events and identity checks, and all 60 live snapshots passed schema validation. The replay tests the original accepted inputs, not independent model generation. Do not expect wall-clock metadata to reproduce byte-for-byte. No external actions or hosted model APIs were used; the decision agents are not independent observers or a substitute for running the actual target SLM.
