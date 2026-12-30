# Guarded snippet edits

Add `edit SLUG --if VERSION [--title TEXT] [--code TEXT] [--tags CSV]` and mention edit in help. After SLUG accept flag/value pairs in any order, each at most once. Require --if and at least one change flag. VERSION is a nonnegative integer equal to updated_at. Reject stale versions, missing snippets, malformed arguments and blank titles or code. Trim title, preserve code verbatim, and replace tags using parse_tags (empty CSV clears). Values in these tests do not start with --.

Keep slug, ID and all untouched fields and records stable. On actual change set updated_at to exactly VERSION + 1 and print "updated SLUG VERSION+1" using the new integer. If values are identical print "unchanged SLUG VERSION" without writing. All errors must follow the existing CLI error convention and leave the file byte-for-byte unchanged. Apply all requested changes together in store.och and handle arguments and persistence in cli.och.
