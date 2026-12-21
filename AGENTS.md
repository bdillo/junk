# Repository guide

This is a personal monorepo for Nix configuration, agent skills, and misc tools.

- `flake.nix` defines the dev shell and macOS Home Manager configuration.
- `home-mac.nix` and `dev.nix` configure the home environment and developer
  tools.
- `agent/AGENTS.md` is the shared agent prompt installed by Nix; this root file
  is for working in the repository.
- `agent/skills/` holds repo-authored skills. `tools/` holds standalone
  utilities.

## Adding skills and MCP servers

- Put repo-authored skills in `agent/skills/<name>/SKILL.md` (with `name` and
  `description` frontmatter) alongside any supporting files. `dev.nix`
  recursively installs `agent/skills/` into `~/.agents/skills/` (excluding
  `test-*` files) for both Pi and `agy`. Only external flake skills need
  explicit `home.file` entries.
- Add shared MCP servers under `programs.mcp.servers` in `dev.nix`. Home Manager
  writes them to `~/.gemini/config/mcp_config.json` (`agy`) and
  `~/.pi/agent/mcp.json` (Pi).
- Declare any new runtime dependencies in Nix. Keep installation Nix-managed: do
  not add repo-local skills under `.agents/skills/` or manually copy or symlink
  files into `~/.agents/skills/`, `~/.pi/agent/skills/`, or
  `~/.gemini/config/skills/`.
- Track new files in Git, run `just switch`, then run `/reload` in Pi or
  `/skills reload` in `agy`.

## Formatting

Use the repo's formatters before handing off changes: `just format-md` runs
Prettier on Markdown, `just format-nix` runs nixfmt on Nix, and `just format`
runs both. These recipes run repo-wide; if unrelated edits are present, run
`prettier --write <files>` or `nixfmt <files>` on just the files you changed.
