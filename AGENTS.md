# Repository guide

This is a personal monorepo for Nix configuration, agent skills, and misc tools.

- `flake.nix` defines the dev shell and macOS Home Manager configuration.
- `home-mac.nix` and `dev.nix` configure the home environment and developer
  tools.
- `agent/AGENTS.md` is the shared agent prompt installed by Nix; this root file
  is for working in the repository.
- `agent/skills/` holds repo-authored skills. `tools/` holds standalone
  utilities.

## Adding a skill

1. Create `agent/skills/<name>/SKILL.md` with `name` and `description`
   frontmatter. Keep supporting scripts and assets in the same skill directory.
2. In `dev.nix`, add Home Manager `home.file` entries to install `SKILL.md` and
   any runtime files it needs under `.pi/agent/skills/<name>/`, preserving their
   relative paths. Declare any new runtime dependencies in Nix as well.
3. Keep skill installation entirely Nix-managed. Do not add skills under
   `.agents/skills/` or manually copy or symlink them into
   `~/.pi/agent/skills/`. Once the new files are tracked by Git, use
   `just switch-mac` to apply the configuration on macOS, then `/reload` in Pi.

## Formatting

Use the repo's formatters before handing off changes: `just format-md` runs
Prettier on Markdown, `just format-nix` runs nixfmt on Nix, and `just format`
runs both. These recipes run repo-wide; if unrelated edits are present, run
`prettier --write <files>` or `nixfmt <files>` on just the files you changed.
