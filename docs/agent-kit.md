# Ochre Agent Kit 1.0.0

The alpha.9 development CLI embeds a [portable skill](../crates/ochre-cli/skills/ochre/SKILL.md). It teaches a coding agent to find definitions, look up built-ins, interpret diagnostics and verify changes using the installed compiler. No model, credentials or network access are needed to install it.

## Try it

From the directory where you want instructions, preview the default AGENTS.md addition. Review the text before writing.

```sh
ochre agent init
ochre agent init --write
```

For a tool-specific installation, select the adapter and provide an optional existing directory. The default directory is the current working directory, even inside a larger project.

```sh
ochre agent init ./my-app --adapter codex,claude --json
ochre agent init ./my-app --adapter codex,claude --write
```

| Adapter | Project file |
| --- | --- |
| agents (default) | `AGENTS.md` |
| codex | `.agents/skills/ochre/SKILL.md` |
| claude | `.claude/skills/ochre/SKILL.md` |
| cursor | `.cursor/rules/ochre.mdc` |
| copilot | `.github/instructions/ochre.instructions.md` |
| opencode | `.opencode/skills/ochre/SKILL.md` |

Use `--all` to select every destination. Choose only the adapters your team uses to avoid duplicate context. For any other tool, `ochre agent skill` prints the full Markdown skill on stdout.

Existing AGENTS.md content stays intact. Ochre appends a marked section once. Other adapters use dedicated files. If a section was edited or an adapter file differs, the command reports a conflict and stops before writing. Compare the preview with your local file and merge changes manually. Symlinks within the selected directory are rejected along installation paths. A filesystem failure during writing can leave earlier additions in place.

With `--json`, check `ok` and inspect `changes`. Each entry reports its relative `path`, proposed `addition`, `action` (create, append, unchanged or conflict) and whether it was `applied`. The report includes independent schema, kit and compiler versions. Preview leaves files untouched. Conflicts and I/O errors exit with status 1.

## Onboarding prompt

> Read the local project instructions and use the Ochre skill. Run ochre build-info and ochre map --json. Find the code responsible for the requested behavior and explain it in plain language. Check unfamiliar APIs with ochre guide. Add a regression test for the change and run ochre verify --json when permitted. Tell me which checks passed, failed or were skipped, and flag unsupported targets.

## Compiler references and CI

- Discover topics with `ochre guide --json` and get the machine-readable built-in API with `ochre guide std --json`. Each function includes its name, parameters, return type and note.
- Use [map and show](inspect.md) for project APIs and the [diagnostic catalog](check-json.md) to interpret errors.
- Compare `say(1)` across all three targets. For a negative example, `say(clock())` passes VM checks and produces E0303 on wasm. See [verification scope](verify.md).

In a trusted checkout with the development CLI on PATH and dependencies installed, a GitHub Actions job can use these steps. Select the backends the project supports.

```yaml
- name: Verify Ochre
  run: ochre verify --target vm,wasm --json > ochre-report.json
- name: Display verification report
  if: always()
  run: cat ochre-report.json
```

Tests can execute top-level project code. Use `--no-tests` for static checks when execution is inappropriate. Review test output for sensitive information before sharing reports.
