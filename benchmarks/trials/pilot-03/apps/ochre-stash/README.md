# ochre-stash

A fast, file-backed **terminal CLI snippet & note manager** built in **Ochre** using `args()`, JSON file persistence, `@slug`, and `@uuid`.

Save reusable commands, code snippets, and notes with tags and languages, pin favorites, search across titles/tags/content, and export your stash to Markdown or JSON.

## Run & Test

```bash
# Type-check & run tests
ochre check src/main.och
ochre test src/main.och

# Run commands (passes CLI args directly to src/main.och)
ochre src/main.och help
```

By default, snippets are stored in `~/.ochre-stash.json`. Override the path with `OCHRE_STASH_FILE`:

```bash
OCHRE_STASH_FILE=./my-stash.json ochre src/main.och list
```

## Commands

| Command | Description |
| --- | --- |
| `add <title> --code <text> [--lang <l>] [--tags a,b] [--pin]` | Save a snippet from inline text |
| `add <title> --file <path> [--lang <l>] [--tags a,b] [--pin]` | Save a snippet from a file |
| `list [--tag <t>] [--lang <l>] [--pinned]` | List snippets in a formatted table (pinned first) |
| `show <slug> [--raw]` | Display a snippet (`--raw` prints only the content for piping) |
| `search <query>` | Search across titles, slugs, tags, languages, and content |
| `pin <slug>` / `unpin <slug>` | Pin or unpin a snippet |
| `rm <slug>` | Delete a snippet |
| `tags` | Show all tags with snippet counts |
| `export [--md \| --json]` | Export your stash as Markdown or JSON |

## Quick Examples

```bash
# Add snippets
ochre src/main.och add "Git Undo Last Commit" \
  --lang bash --tags git,cli --pin \
  --code "git reset --soft HEAD~1"

ochre src/main.och add "Pretty Print JSON" \
  --lang bash --tags json,cli \
  --code "python3 -m json.tool"

# List and filter
ochre src/main.och list
ochre src/main.och list --tag git
ochre src/main.och list --pinned

# Search
ochre src/main.och search reset

# View or pipe raw content
ochre src/main.och show git-undo-last-commit
ochre src/main.och show git-undo-last-commit --raw

# Export to Markdown
ochre src/main.och export --md > snippets.md
```
