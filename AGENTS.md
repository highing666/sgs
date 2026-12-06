## Agent skills

### Issue tracker

GitHub Issues (`highing666/sgs`, via `gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five canonical roles (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context (`GLOSSARY.md` and `docs/adr/` at repo root). See `docs/agents/domain.md`.

### Sandbox toolchain

On macOS sandboxes where `/var/db/xcode_select_link` is unreadable, prefix `make`, `cargo`, and `python3` commands with `DEVELOPER_DIR=/Library/Developer/CommandLineTools SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk`.
