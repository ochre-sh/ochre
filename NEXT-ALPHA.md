# Next alpha • make the first ten minutes count

This is a development plan. The published language and playground remain pinned to alpha.7 until a release is verified.

## 1. Write less, learn one rule at a time

Start with a top-level greeting, then change a variable, transform a list and build a record. Show working output at each step. Teach `say` for line output and preserve `println` for compatibility. Keep `fn main` for projects. See the [alpha.8 syntax guide](ALPHA8.md). Teach existing callback inference before introducing more syntax.

Allow User { name } where User { name: name } works. Use lexical lookup and the existing type checks. Preserve both spellings in fmt. Point at the actual field names for duplicates and offer actionable help for common mistakes. Check explicit and short forms together in the VM, formatter, checker and development WASM. Gate promotion on editor grammar support.

## 2. Recover from mistakes

Identify development builds independently of the package version. Recheck #14 and #15 with external timeouts, including nested workers, primary failures and uninterruptible operations. Verify external edits in a real editor with watched-file support. Exercise cold, warm, unavailable and interrupted native builds on each supported platform. Never remove another active build's files.

Keep edits when switching playground examples. Let learners stop runaway programs and recover after errors. Link the shortest example to the tour. Make long articles comfortable to read on phones and desktops. Test keyboard navigation, reset, and output separation.

## 3. Ship evidence with the candidate

- Run workspace tests, release-mode task tests, Linux native smoke checks and the public application fixtures. Verify installed CLI identity and SHA-256 against the exact candidate. Repeat on macOS and Windows before claiming parity.
- Compare alternating, output-checked runs on one quiet machine. Track startup, VM list edits with retained snapshots, task fan-in, native cold and warm builds and browser first run separately. Report median, range and peak memory. Investigate repeatable regressions before optimizing.
- Test the candidate WASM separately. Update the pinned binary, specification, examples and migration notes together only after approval. Check every docs route and runnable example. Keep unsupported native features explicit.
- Ask five newcomers to greet someone, fix a field typo and transform a list without coaching. Record time to first output and where they stop. Revisit syntax if fewer than four finish in ten minutes.

## After these gates

Use a small command-line data importer to drive checked JSON decoding with field paths, safe saves and streaming input. Exercise args() and imported test discovery before changing either contract. Defer package management and broader native coverage until the importer demonstrates a concrete need.
