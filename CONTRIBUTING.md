# Contributing

Use a feature branch and a reviewed PR. Keep changes focused: documentation, tests and runtime changes should be distinguishable in review. Follow the existing [scope](PROJECT_SCOPE.md), [contract](Framework/LLM_SLM_CONTRACT.md) and schema invariants.

- Verify claims against the exact code revision; update affected docs and regression tests together.
- Use synthetic examples and temporary databases. Never include private instance state, correspondence or proprietary training material in a PR.
- Run the Python tests and validator documented in [README](README.md#development); include failures and unavailable checks.
- Keep historical plans and results dated or revision-pinned. Don't claim parity, autonomy or human equivalence based on transport tests.
- Preserve host/core boundaries; do not silently add new runtime switches, provider-specific coupling or unmeasured optimizations.

The existing [PolyForm Shield license](LICENSE) remains unchanged.
