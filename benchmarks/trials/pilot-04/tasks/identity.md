# Imported snippets sometimes target the wrong record

A migrated stash contains a snippet whose old ID happens to match another snippet's slug. A user says the preview showed the wrong content and removing one entry removed both. Moving the rows around changes the symptoms.

Make targeting consistent across the CLI and store. The documented slug must win. People still use old IDs when there isn't a slug match. Keep the usual case and whitespace handling. Assume unique nonempty slugs and unique nonempty IDs within their respective namespaces.
