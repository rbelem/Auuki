# Auuki agent instructions

## Read before native work
When changing the native app, architecture, or toolkit, read MIGRATION_ANALYSIS.md and INTEGRATION_NOTES.md first. They hold the decisions, the deletion list, the open risks, and the verification evidence.

## Guardrails
Run ./scripts/check_all.sh before declaring native work done. Run devbox run verify:formal when a state machine changes.

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on the fork `rbelem/Auuki` (origin is upstream; do not file there). See `docs/agents/issue-tracker.md`.

### Triage labels

Five canonical triage roles (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
