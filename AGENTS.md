# Auuki agent instructions

## Read before native work
When changing the native app, architecture, or toolkit, read MIGRATION_ANALYSIS.md and INTEGRATION_NOTES.md first. They hold the decisions, the deletion list, the open risks, and the verification evidence.

## Guardrails
Run ./scripts/check_all.sh before declaring native work done. Run devbox run verify:formal when a state machine changes.

### Android emulator rendering

Run `scripts/start-emulator-lavapipe.sh`. The AVD needs `-gpu lavapipe`;
SwiftShader reports `max_compute_workgroups_per_dimension = 0`, so Rune cannot
create a device. `scripts/build-android-apk.sh` compiles `wgpu-types` without
debug assertions so the debug APK does not enable Vulkan debug utils, which
SIGSEGV in the emulator's `vkSetDebugUtilsObjectNameEXT`. See the header of
`scripts/verify-android-ui.sh` for the full verification path, including the
non-black screencap assertion.

## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues on the fork `rbelem/Auuki` (origin is upstream; do not file there). See `docs/agents/issue-tracker.md`.

### Triage labels

Five canonical triage roles (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
