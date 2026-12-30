# Move a short link

Add POST /links/:code/move accepting a JSON object with nonblank string "to" and nonnegative integer "hits" (optimistic precondition). Ignore extra fields. Normalize the destination via the existing slug rules but reject an empty result. Validation order is method (405), invalid payload (400), missing source (404), stale hits (409), collision with another link (409). Paste slugs are independent. Equal normalized destination and source is a successful no-op. Use the existing JSON error envelope and 500 for store failures.

Change only the link code, preserving order, metadata, counters and pastes. Return 200 with the standard LinkView using the new short_url. Only persist an actual change. Failures and no-ops must leave the file byte-for-byte unchanged. The old URL must stop resolving and the new one must track hits normally. Keep the request inside the existing lock, put the transformation in store.och and routing in routes.och.
