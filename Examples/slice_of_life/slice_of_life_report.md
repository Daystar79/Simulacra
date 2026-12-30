# A day in Noor's workshop

**Synthetic runtime demonstration — not a consciousness, autonomy or model-quality test.**

Revision: [`76500b9e845e`](https://github.com/Daystar79/Simulacra/commit/76500b9e845ee1632ebe208e599dd38d16f93b7c). Thirty scripted host decisions interact with the actual Python Simulacra/Golem runtime in a fresh temporary SQLite database. No live model API, private character, or external actions. Noor Bell is an original hypothetical bicycle mechanic. The observations, dialogue and decisions are authored by a demonstration agent; the numerical states, event receipts, remembered cues and goal carry-forward are generated/stored by the runtime.

A fixed UTC clock advances 06:00–19:30. Hunger is a dimensionless simulation score, not a biological measurement. Fixture: initial hunger 40, awake hunger accrual 6 per hour (custom test calibration), 30-minute idle interval, autonomous behavior timer disabled to isolate ordinary quiet wakes. The harness calls the same setup, enqueue, advance, projection, packet-validation and resolve functions used by the host loop with an explicit clock. A new database connection is opened on every turn. All data stays temporary other than this sanitized report and its JSON trace.

## Trace

| Turn | UTC | Event | Scripted decision recorded | Hunger before → after |
|---:|---|---|---|---:|
| 1 | 06:00 | world | Gets dressed and opens the curtains. | 40.00 → 40.00 |
| 2 | 06:20 | world | Drinks tea by the window. | 42.00 → 42.00 |
| 3 | 06:45 | world | Eats breakfast. | 44.50 → 34.50 |
| 4 | 07:15 | world | Walks to the workshop. | 37.50 → 37.50 |
| 5 | 07:40 | world | Inspects the brake housing. | 40.00 → 40.00 |
| 6 | 08:00 | incoming | Notes Jo needs the bicycle by late afternoon. | 42.00 → 42.00 |
| 7 | 08:25 | world | Selects and measures the replacement cable. | 44.50 → 44.50 |
| 8 | 09:00 | incoming | Declines to skip the brake test. | 48.00 → 48.00 |
| 9 | 09:20 | world | Tightens the new cable. | 50.00 → 50.00 |
| 10 | 09:45 | world | Marks the rubbing shoe for adjustment. | 52.50 → 52.50 |
| 11 | 10:10 | world | Places their bicycles on the work list. | 55.00 → 55.00 |
| 12 | 10:40 | world | Sits with tea for a few minutes. | 58.00 → 58.00 |
| 13 | 11:00 | world | Rechecks wheel alignment. | 60.00 → 60.00 |
| 14 | 11:30 | world | Puts the delivery away. | 63.00 → 63.00 |
| 15 | 12:00 | world | Returns to the wheel stand. | 66.00 → 66.00 |
| 16 | 12:30 | idle | Keeps working on the brake instead of eating yet. | 69.00 → 69.00 |
| 17 | 13:00 | idle | Sets the tools down and eats lunch. | 72.00 → 37.00 |
| 18 | 13:30 | world | Tests the front and rear brakes. | 40.00 → 40.00 |
| 19 | 14:00 | world | Records the successful test. | 43.00 → 43.00 |
| 20 | 14:30 | incoming | Checks whether the earlier deadline is recalled. | 46.00 → 46.00 |
| 21 | 15:00 | world | Clears the workbench. | 49.00 → 49.00 |
| 22 | 15:30 | world | Writes tomorrow's appointment on the work list. | 52.00 → 52.00 |
| 23 | 16:00 | world | Sweeps and stores the tools. | 55.00 → 55.00 |
| 24 | 16:30 | world | Locks the workshop. | 58.00 → 58.00 |
| 25 | 17:00 | world | Walks home and looks in the bookshop window. | 61.00 → 61.00 |
| 26 | 17:30 | world | Eats dinner. | 64.00 → 24.00 |
| 27 | 18:00 | incoming | Acknowledges the message. | 27.00 → 27.00 |
| 28 | 18:30 | world | Leaves tomorrow's work until tomorrow. | 30.00 → 30.00 |
| 29 | 19:00 | idle | Reads the promised chapter without sending a message. | 33.00 → 33.00 |
| 30 | 19:30 | world | Closes the book and tidies the table. | 36.00 → 36.00 |


## Verified checks

- Event receipt count: 30 resolved, 0 pending or failed.
- Identity name, age and birthday match the authored card in all 30 projected requests; card bytes unchanged.
- Turn 16 is a runtime-generated quiet event: hunger reaches 69.00 and the agent defers the need with a reason in the persisted ledger, rather than treating the signal as an enforced action.
- At turn 17 hunger rises to 72.00 before the meal decision and drops to 37.00 after the runtime applies the recorded food-intake effect. The cost of waiting is visible in state.
- The shift deadline explicitly remembered at turn 6 is retrieved by ID in the turn-20 request. The repair goal is present as completed; the chapter-reading goal is completed on a quiet wake and remains complete on turn 30.
- Three turns are runtime-generated idle events (turns 16, 17 and 29), without an incoming message.

## Limitations

This is one deterministic worked example, not independent evidence of spontaneous initiative, natural-language reasoning, human physiological fidelity, or metaphysical agency. The adapter selected all decisions; it was not a blinded LLM evaluation. The initialized state and calibration are test conditions, not claims about real people. Further research should run matched, randomized scenarios across multiple host models and compare against a stateless control with independent evaluation.

Run with `python slice_of_life.py /path/to/Simulacra` from a Python 3.12 environment with the repository requirements installed.
