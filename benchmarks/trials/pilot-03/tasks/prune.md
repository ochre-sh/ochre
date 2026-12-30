# Atomic paste cleanup

Add POST /pastes/prune taking a JSON object with required integer "max_views" >= 0, required nonempty string "language" (trim it, exact case-sensitive match, "*" for all), and optional boolean "dry_run" default false. Reject malformed JSON and wrong types, including explicit null. Ignore unknown fields. Use existing JSON errors (400 invalid body, 500 store failure). This POST must coexist with the existing GET and DELETE /pastes/:slug routes, including a paste literally named prune.

Select pastes with views <= max_views matching language. Return 200 JSON {"slugs":[...],"count":N,"dry_run":BOOL} listing selected slug IDs in original order. Remove them in one save unless dry_run. Preserve every other record and order. Errors, dry runs and no matches must leave the file byte-for-byte unchanged. Put selection and transformation in store.och, request handling in routes.och, and keep the operation inside the existing lock.
