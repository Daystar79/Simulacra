# Autonomous Actions

The synthetic person persists in an environment with a clock, ongoing activities, and commitments. Golem accounts for elapsed time and changes in the body. Simulacra can reconsider what to do when something changes, when work finishes, or when the clock offers time to reflect. The host executes supported choices and records their results. The runtime serializes decisions so every event sees consistent state. Activity and elapsed time carry across decisions, quiet periods, and restarts.

## Configure the host

For each participating profile, call `golem loop ... configure-behavior settings.json` using the trusted character route and the active context manifest if the profile is bound. Example settings for a fictional profile with one authorized chat recipient follow.

```json
{
  "interval_seconds": 300,
  "capabilities": ["read", "write", "rest", "sleep"],
  "contacts": {
    "ari": {"channel": "room", "quiet_utc": [22, 7], "min_interval_seconds": 3600}
  }
}
```

The host lists simulated capabilities after checking the current environment and resources. The contact keys are stable host recipient IDs. The channel is an opaque route resolved by the host. An empty contact map disables outbound contact. A configured route represents standing permission. Apply channel availability, audience rules, and opt-outs at delivery as well. The runtime rechecks configured routes, quiet hours in UTC, and pacing when a worker claims a message. A blocked attempt finishes without automatic redelivery.

Keep the host scheduler running and forward environmental observations as they arrive. World events and scheduled activity events that are ready take precedence over an overdue periodic evaluation. Each profile also has a persisted deadline for an unprompted opportunity to reconsider. Missed clock opportunities collapse into one evaluation. Scheduled activities keep their own due times, and host workers can continue work during periods with no model call.

Clock-triggered autonomous evaluations send shorter decision instructions. When the character chooses `inactive`, the private resolution receipt includes `next_wake_at`, the earliest queued event or next evaluation deadline at resolution time. A host with a timer can wake at that time and handle incoming or newly scheduled events sooner. A host that already uses a heartbeat can keep it. The timestamp is operational metadata and stays out of user-facing messages.

Before loading a model prompt, call `golem loop ... wake-status` on the scheduler's trusted profile route. This read-only check returns a `wake` flag for due or pending work and a `next_wake_at` hint when idle. `delivery_due` signals a separate delivery worker. Recheck readiness on scheduled wakes and call the normal bound runtime for actual decisions. Golem's clock and physiology continue to use elapsed time at the next tick. Simulacra chooses how to respond to the body and what to do during an evaluation.

When readiness reports `maintenance_due`, run `maintenance` locally and check readiness again. Golem can finish that previously authorized sleep interval. Pending decisions, earlier behavior evaluations, and fresh dream opportunities go to the bound host.

Autonomous Actions are **on by default** for profiles with a stable character ID. The default interval is one hour, with simulated capabilities enabled and no outbound contacts. Existing databases pick up the defaults on first read. Use `configure-behavior` to override the interval, capabilities, and contacts, or pass `{"enabled": false}` to disable the loop. Databases without a character ID retain their opt-in behavior since request judgments and delivery IDs require a stable ID.

## Evaluate and persist a choice

The prepared packet includes `behavior_context` when configured. It describes the base possibilities, a bounded selection of relevant acquired branches, available contact routes, recent delivery results, and any prior judgment for the current request. Feasibility comes from the host's capability list and the current state. Simulacra determines desirability. The runtime supplies no preferred behavior or emotion-to-action mapping.

A decision may include `behavior.choice` with `select`, `continue`, `interrupt`, `refuse`, `defer`, `withdraw`, `propose`, or `inactive`. Use `branch` for a selected possibility and optional `reason` for a private appraisal. Use the existing `activity` operations for a timed action. Report observed outcomes through the existing `outcome`, `experience`, and memory fields. Acquiring a branch with `behavior.discovery` requires a stable `id`, existing `parent` discipline or branch, `description`, and optional existing simulated `capability`. Its originating event is retained. An unsupported branch remains a possibility to consider.

A timer decision needs an explicit choice or a private report, such as an activity, a dream, or a need deferral. A body check alone leaves the turn pending for correction. Only an explicit `inactive` choice counts as inactivity. Recent continuity preserves that choice and its reason, while its narration stays in the private ledger.

For a specific incoming request, the trusted transport supplies a stable `request_id` and speaker ID. Use `behavior.request_choice` to explicitly accept, refuse, defer, or withdraw. Reuse that request ID for an unchanged request. An unrelated activity leaves the original judgment intact. A revision records a new event. Retries of the same event use its committed receipt.

For outbound contact, return a choice such as the following alongside the normal event identifiers and `body_check`.

```json
{
  "behavior": {
    "choice": "select",
    "branch": "contact",
    "recipient": "ari",
    "message": "Want to sit with me for a while?",
    "reason": "She would like company."
  }
}
```

The character can originate this choice on a clock turn. An autonomous turn uses the contact capability for public delivery. A validated selection queues a durable delivery ID on the same transaction as the character's private decision. Report a later emotional appraisal from an actual outcome. Sending a request leaves the requested interaction unresolved.

## Deliver and record the outcome

These commands are for the trusted host. They use the same profile and UUID checks as other host operations.

1. Call `golem loop ... behavior-claim`. A claim contains only the stable ID, channel, recipient, and exact public message. The adapter uses the configured route to send that message and uses the ID as a transport idempotency key when supported.
2. Record the actual result with `golem loop ... behavior-result result.json`. The JSON contains `id` and `status`, where status can be `sent`, `blocked`, `unavailable`, `failed`, or `unknown`. Reporting the same result is safe to retry. The next evaluation can see the result and choose what to do.
3. If a worker stops after claiming a message, use `behavior-deliveries` to find its operational ID. Reconcile it with the transport before reporting success or choosing another send. The queue does not hand the same claimed message to a second worker. An unknown result pauses further contact to that recipient until the host reconciles it.
4. A real recipient response is an incoming event. When the adapter can correlate it, include `related_delivery_id` and the actual sender. If the recipient explicitly supplied a structured choice, forward it as `interpersonal_response` with `accepted`, `declined`, `deferred`, or `withdrawn`. To withdraw an unsent request, use `behavior.choice: withdraw` with its `delivery_id`.

An unavailable or blocked action retains the original intention in the private event ledger and a distinct execution result. No bodily effect, completed work, or public reply is attributed to that attempt. An ordinary incoming reply still uses the accepted `reply` contract. Simulated activities use the existing ledger and physiology transitions.

## Act in the host environment

The environment and host provide the character's world at all times. Poll the character's authorized tools and resources when preparing a decision prompted by a world event, activity deadline, conversation, or clock check. Pass the inventory through `prepare --world inventory.json` or `wake_character(..., world_snapshot=inventory)`. Use `kind: world` for an environmental observation that should reach the person as it occurs. Send physical sensory measurements through the existing event stimulus contract.

```json
{
  "observations": ["The private drafts workspace is available."],
  "tools": [
    {"id": "private-draft", "branch": "write", "description": "Save a new private draft. Supply text."}
  ]
}
```

The runtime retains the observed inventory with that event. Simulacra chooses an endeavor and sends `behavior.choice` as `select`, the tool's `branch`, and `behavior.tool_call` with the advertised `id` and an `arguments` object. Include the usual event IDs and `body_check`. The host can carry out the selected action independently of any further inference call. Project progress can reflect the result once the host verifies it.

The host worker follows the same bound character route for each step.

1. Poll again and pass the current inventory to `world-claim inventory.json`. `wake-status` can report `world_action_due` independently of whether a model turn is due.
2. Match the returned tool ID to the host's registered handler, validate its arguments, and execute through that handler using the returned action ID for idempotency. For a private draft, the host chooses and confines the destination to the character's private workspace. The model supplies content, and the handler verifies the file exists before claiming success.
3. Report the observed outcome with `world-result result.json`. Use `id`, `status` (`completed`, `failed`, `blocked`, `unavailable`, or `unknown`), and a brief `result` describing what happened. `completed` requires that description. Keep secrets, filesystem paths, and raw tool output off the model and public routes.
4. Use `world-actions` to reconcile an attempt interrupted after claim. An unconfirmed attempt is never handed out a second time. A tool missing during a fresh check is recorded as unavailable.

A new tool result queues a timestamped world event so the host can invite a follow-up immediately. Exact receipt retries create one event. If a result arrives while the character is sleeping, it is kept for their next natural wake. Tool registrations and access remain host-owned. External publication requires the host's existing approval policy.

## Boredom and curiosity

Golem persists both readings in the character's existing runtime state and updates them from elapsed time once per prepared event. Awake repetition can build boredom. Sleep and rest pause it, while absorption, new observations, actual reading progress, and confirmed actions ease it. Curiosity keeps independent readings for unfinished shelf books and active projects. A relevant observation can renew the pull of a quiet target. Open targets soften slowly, and completion removes them. The felt `curiosity` emotion remains available through the existing emotion report.

`behavior_context.drives` exposes these readings when the person is awake, including on environmental events and incoming messages. They inform Simulacra's judgment. Inactivity, deferral, and refusal remain available at every intensity. These readings use initial shared rates and require no database migration.

## Foreground focus

Golem and Simulacra share one foreground focus per person. Sensations and emotions continue to evolve, while activities and host work keep their own progress. A focus shift does not stop an activity or discard the feelings that were already present. If attention leaves a book, its next unread passage stays available. Focus persists across events and restarts.

Golem can pull focus to the strongest eligible sudden perception, a sharp rise in pain, or the onset of a protective reflex. The prepared packet shows the new focus and, when applicable, what held attention before it. Other observations remain available. A steady sensory trace or a continuing reflex does not repeatedly pull attention. The awake focus clears during sleep.

Simulacra can set `focus` to one ID from `attention.available`, pick the activity it just started, or send `null` to release focus. Omit the field to keep the current focus. A character can redirect focus immediately after noticing a bodily interruption. The IDs refer to known activities, goals, unfinished books, work, bodily perceptions, or the current event. Focus grants no tool permission. Hosts keep these readings private and deliver only the accepted public reply or authorized outbound communication.

## Pursue a want when an opportunity arises

Use existing goals and motivations for wants that carry across events. Simulacra can add, revise, or let go of them through the existing goal and motivation contracts. Golem's boredom reading also counts as a want: when it reaches the present or strong band, a restlessness-driven opportunity appears alongside any goal-driven ones. Felt emotion and relational pull count too: longing or loneliness offers a reach-out step, jealousy surfaces the relationship as something to address, and the character's own desire — attraction, bodily drive, or boredom looking for company — can offer an intimate step toward a contact, whatever the bond depth. The want is the character's to have; the act is gated separately: an intimate approach is blocked while threat is present and after any prior refusal or withdrawal from that person, and the recipient is always free to decline. Adult eligibility (canon_adult and age 18+) is enforced in Golem and never overridden here. When there is a matching available step, `behavior_context.opportunities` offers up to two possibilities drawn from the current tools, authorized contact routes, unfinished books, and simulated activities. Foreground focus and fresh observations can make a possibility more relevant. Historical benefit and cost appear only when there is evidence from a previous appraisal.

Simulacra weighs the gain, cost, uncertainty, and cost of waiting in context. It can use an offered step, choose something else, wait, continue what it was doing, or leave the moment quiet. The offer confers no permission and does not set the character's manner toward anyone. A contact offer uses an existing authorized route, and the recipient remains free to decline.

To attach a forecast to a chosen step, select the matching branch and include its event-scoped `behavior.opportunity` ID. Optionally provide `behavior.expectation` with `benefit` and `cost`, plus `wait_cost` when useful. Each score is an integer from 0 to 100. The prior expectation stays with the action. On a verified tool result, linked recipient response, or completed activity, Simulacra can report the actual `experience.benefit` and `experience.cost`. The runtime compares them with the recorded expectation and learns from the observed result. Sending a message records delivery. The response establishes what the recipient did.

## Privacy and verification

Publish only the host delivery payload required by the destination. Keep prepared turns, diagnostic results, `status`, `timeline`, and `behavior-metrics` on operator routes. A private thought, emotion, or unexecuted intention stays private unless the character chooses to express it. Host adapters must apply that boundary to notifications, exports, user logs, and any user-facing API. Administrators with database or inference-host access can inspect private records.

The Python callback path records elapsed model-call time for autonomous evaluations. `behavior-metrics` reports private counts for timer evaluations, resolutions, inactivity, acquired branches, and delivery states. These counts measure operation, not personality. A downstream transport worker must implement the claim and result contract before real outbound messages can be delivered. The repository supplies the queue and host API, and tests it with controlled decisions and a simulated delivery worker.
