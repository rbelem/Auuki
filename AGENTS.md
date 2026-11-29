# Auuki agent instructions

## Read before native work
When changing the native app, architecture, or toolkit, read MIGRATION_ANALYSIS.md and INTEGRATION_NOTES.md first. They hold the decisions, the deletion list, the open risks, and the verification evidence.

## Guardrails
Run ./scripts/check_all.sh before declaring native work done. Run devbox run verify:formal when a state machine changes.
