# Rename a tag across the stash

Add CLI command `retag OLD NEW [--dry-run]` and mention retag in help. Each argument must be one tag, normalized with the existing slug rules. Reject commas, empty normalized tags, identical normalized names, wrong arity or flags anywhere except the final optional switch. Reject a missing source tag. Errors must use the existing CLI error convention and leave the file byte-for-byte unchanged.

On every matching snippet replace OLD with NEW and deduplicate tags in first appearance order after substitution. Preserve snippet order and all other fields, including timestamps. Print exactly "updated N" on success or "would update N" for a dry run (N counts matching snippets, including collisions). A dry run must never write. Persist the whole operation with a single save and propagate write errors. Implement the transformation in store.och and argument handling in cli.och.
