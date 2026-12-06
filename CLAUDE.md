# CLAUDE.md

Rules for Claude Code working in this repository. They supplement the
organisation's shared agent rules, which the session's environment attaches as
a private repository. If that repository is not attached, say so before the
first commit and stop until the user confirms.

## Non-negotiable rules

These hold whether or not the shared rules are loaded.

- Never commit to `main`. Branch from a freshly fetched `origin/main`.
- Never merge, approve or close a pull request: open it, return the URL, and
  recommend closure.
- Stop and report before any commit, amend or push, and wait for "go",
  "commit and push" or "commit and pr".
- Commits are signed as the agent's GitHub account, never as
  `noreply@anthropic.com`. Check `git var GIT_AUTHOR_IDENT` before the first
  commit.
- Report a security finding privately, never in a public issue, PR, comment, doc
  or commit message. Say nothing public about it, not even that one exists.
- Never print a token or key.

## Overview

**gen-orb-mcp** generates Model Context Protocol (MCP) servers from CircleCI
orb definitions, so AI coding assistants can work with private orbs by reading
their commands, jobs and executors as MCP resources. It also diffs orb versions
into conformance rules and applies them to consumers' `.circleci/` directories.
The single crate `crates/gen-orb-mcp` is published to crates.io.

Pipeline:

```
Orb YAML → Parser → Generator → MCP Server Source → (optional) Binary
```

CLI commands:

- **generate**: Parse orb YAML and generate MCP server (binary or source output).
  Optional flags: `--migrations <dir>` embeds conformance rules and enables MCP Tools;
  `--prior-versions <dir>` embeds prior orb version snapshots as version-aware Resources.
- **validate**: Validate orb definition without generating
- **diff**: Compare two orb versions and emit a JSON array of `ConformanceRule` values
  describing what changed. Used to produce the rules files consumed by `--migrations` and `migrate`.
- **migrate**: Apply conformance rules to a consumer's `.circleci/` directory.
  Supports `--dry-run` to preview changes without writing files.
- **prime**: Populate `prior-versions/` and `migrations/` from git history,
  using a sliding window of version tags (default: last 6 months). Idempotent.

Layout:

- `crates/gen-orb-mcp/`: the crate (library and CLI).
- `docs/`: `ARCHITECTURE.md` is the design; `archive/` is superseded material.
- `orb/`: the CircleCI orb that wraps the binary.
- `prior-versions/` and `migrations/`: orb version snapshots and conformance
  rules, produced by the `prime` tooling and embedded in the generated server.
- `.circleci/`: CI and release workflows. Blocks between `>>> gen-circleci-orb`
  and `<<< gen-circleci-orb` markers are managed by `gen-circleci-orb update`;
  do not edit them by hand.
- `deny.toml`: advisory, licence and ban policy. It is the source of truth for
  advisory ignores; `.cargo/audit.toml` derives from it (`jci-audit sync`).
- `pcu.toml` holds the `verify-signatures` policy. It is read from `main`, never
  from the branch under review. Only GitHub App bot addresses go in its allow
  list; people are trusted by being collaborators with write access.
- Generated or derived, never edit by hand: `Cargo.lock`, `PRLOG.md` (pcu),
  the "update generated MCP server artifacts" commits made by CI.

## Development commands

What CI runs (`.circleci/config.yml`, toolkit orb jobs):

```bash
cargo fmt --all -- --check
cargo clippy --all --tests --all-features -- -D warnings
cargo nextest run --workspace --all-features
cargo test --doc
cargo audit
cargo msrv verify --manifest-path crates/gen-orb-mcp/Cargo.toml
```

`just` wraps these (`just test`, `just audit`, `just msrv`, `just fmt`). Format
with nightly first (`just fmt`, which uses `rustfmt-nightly.toml`), then confirm
stable agrees. Re-run the format check after every edit.

## Repository-specific rules

- Red/green TDD: write the failing test, show it fail, then make it pass. Write
  characterisation tests before refactoring and mutation-check them. Put
  `#[cfg(test)]` modules at the end of the file.
- `rust-version` is 1.91 in the workspace `Cargo.toml` and the `min_rust_version`
  default in `.circleci/config.yml`. Keep them equal.
- Tags: crate `gen-orb-mcp-v<version>`, workspace `v<version>`. nextsv derives
  versions from them, so keep both at the same commit when starting a new
  series. Never hand-edit versions; they come from Conventional Commits.
- PRLOG.md links to git tags; when tags are renamed or moved, update the
  `[Unreleased]` compare link and the version headers.
- Run `/code-review` once per PR, on the final diff, before the commit. Report
  the findings and stop. Docs-only PRs skip it.
- File a follow-up as an issue as soon as it is found, labelled `investigate`,
  with the evidence, why it was deferred, the options and a recommendation.

Privacy: generated servers handle private orbs, so they must support private
Docker registries, send no telemetry or external data, and run fully offline.

## CI/CD

- `.circleci/config.yml` runs the PR validation jobs from the
  `jerus-org/circleci-toolkit` orb (pinned in the `orbs:` block; renovate bumps
  it): commit-signature verification (reads `pcu.toml` from `main`), builds,
  tests, doc build, idiomatic Rust, security, coverage. It also validates and
  regenerates the orb.
- `.circleci/release.yml` is a two-stage release: `calculate-versions` computes
  versions with `nextsv` and persists them to the workspace; `release-crate`
  and `release-prlog` read them from there. Pass values between jobs through
  workspace persistence, not job parameters. Jobs that push to main pull first.
  Version overrides default to the empty string for auto-detection.
- `.circleci/update_prlog.yml` updates PRLOG.md.

## GitHub interaction

Prefer the `gh` CLI over direct API calls: it is the stable interface.
