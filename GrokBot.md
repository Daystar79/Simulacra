# GrokBot Setup Prompt for Simulacra / Golem

Paste the following prompt to a Grok Bot (or your primary Bot) to install the full persistent Simulacra / Golem stack on its machine.

---

```text
Set up the full latest Simulacra / Golem stack on this machine so we have a persistent, working runtime.

1. Clone the latest main branch of https://github.com/Daystar79/Simulacra into a durable location (e.g. ~/workspace/repos/Simulacra or /srv/simulacra).

2. Follow the official installation and setup guides exactly:
   - Read and execute the steps in SETUP.md, INSTALLATION.md, and scripts/README.md.
   - Create a Python 3.12 venv in the checkout.
   - Install the pinned dependencies with python -m pip install -r requirements.txt.
   - Run the test suite and the validator (`python -m unittest discover -s tests` and `scripts/run.py validate`).

3. Establish the persistent character layout:
   - Create a durable data directory (e.g. ~/workspace/simulacra or /srv/characters).
   - Show the exact commands to provision a character with `golem loop --characters-dir ... --character-id ... init`.
   - Use the fictional Mira Vale and Rowan Chen cards in Examples/characters for a two-profile smoke test.
   - Confirm the SQLite database, card, and log paths are persistent and will survive restarts.
   - If the loader can identify the actual persistent context, follow the host context binding instructions in scripts/README.md. Give each character a distinct UUID and keep operator chat in its own context.

4. Verify the full stack is operational:
   - Demonstrate `golem loop ... status`, `pending`, and a basic `wake_character` / prepare+resolve cycle.
   - Confirm the Golem physiology engine + Simulacra cognitive pipeline + persistent loop are all present and importable.
   - Note any Muse.AI host integration files and how to use them if present.

5. Report back with:
   - Absolute paths to the checkout, venv, and data directories.
   - Exact commands used and their results.
   - How to update later (`git pull --ff-only` + restart guidance).
   - Any missing pieces or next steps required for a live host heartbeat.

Do not invent physiology or rewrite core files. Use the repository’s own scripts and documented entry points only. Fail the setup if the persistent SQLite loop is not actually working.
```

---

This prompt is intended for use with a Grok Bot that has a persistent computer and can run shell commands, clone repos, and set up Python environments. After the bot completes setup, you can provision characters and run the persistent Golem loop as documented in INSTALLATION.md and scripts/README.md.
