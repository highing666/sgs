## Agent skills

### Issue tracker

GitHub Issues (`highing666/sgs`, via `gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five canonical roles (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context (`GLOSSARY.md` and `docs/adr/` at repo root). See `docs/agents/domain.md`.

### Workflow & sandbox

- **Worktrees**: create with `make worktree-add NAME=<n> BRANCH=<b> [BASE=HEAD]` (APFS-clones `target/` and links `web/node_modules`). Install or update npm packages in the main workspace before creating or syncing worktrees.
- **Verification split**: run `make check-sandbox` inside the sandbox; run only `cargo test -p sgs-server` and `make test-e2e` outside the sandbox when loopback sockets or Chromium are blocked.
- **macOS sandbox toolchain**: when `/var/db/xcode_select_link` is unreadable inside the sandbox, prefix `make` with `DEVELOPER_DIR=/Library/Developer/CommandLineTools` (`Makefile` exports `SDKROOT`), and prefix direct `cargo`/`python3` commands with `DEVELOPER_DIR=/Library/Developer/CommandLineTools SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk`. Outside the sandbox, invoke `make`/`cargo`/`python3` bare.
