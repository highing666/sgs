## Agent skills

### Issue tracker

GitHub Issues (`highing666/sgs`, via `gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five canonical roles (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context (`GLOSSARY.md` and `docs/adr/` at repo root). See `docs/agents/domain.md`.

### Workflow & sandbox

- **Worktrees**: create with `git worktree add -b <b> /tmp/sgs-worktrees/<n> <base>` outside the sandbox, then run `make -C /tmp/sgs-worktrees/<n> worktree-setup` inside the sandbox (APFS-clones `target/` and links `web/node_modules`). Install or update npm packages in the main workspace before creating or syncing worktrees.
- **Sandbox boundary**: `.git` writes (`commit`/`merge`/`push`/`worktree`), `gh` CLI (`~/.config/gh/config.yml`), `cargo test -p sgs-server`, and `make test-e2e` run outside the sandbox. Keep all other builds and `make check-sandbox` inside the sandbox; sandboxed implementer subagents leave a clean, verified worktree for the coordinator to commit.
- **macOS sandbox toolchain**: when `/var/db/xcode_select_link` is unreadable inside the sandbox, prefix `make` with `DEVELOPER_DIR=/Library/Developer/CommandLineTools` (`Makefile` exports `SDKROOT`), and prefix direct `cargo`/`python3` commands with `DEVELOPER_DIR=/Library/Developer/CommandLineTools SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk`. Outside the sandbox, invoke `make`/`cargo`/`python3` bare.
