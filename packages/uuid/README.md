# uuid

Parse, validate, inspect and construct RFC 9562 / RFC 4122 UUIDs in Ochre.

## Install

```sh
ochre add uuid
```

## Use

```ochre
import "@uuid"

let id = uuid.parse('{550E8400-E29B-41D4-A716-446655440000}')
say(id)
say(uuid.version("550e8400-e29b-41d4-a716-446655440000"))
say(uuid.variant("550e8400-e29b-41d4-a716-446655440000"))
```

## API

- `is_valid(value)` checks strict canonical `8-4-4-4-12` hex format.
- `parse(value)` normalizes canonical, compact 32-hex, `{braced}` and `urn:uuid:` inputs into canonical lowercase form.
- `to_compact(value)` and `to_urn(value)` format any valid UUID input.
- `equal(a, b)` compares two UUIDs regardless of case or surrounding format.
- `nil()`, `max()` and `is_nil(value)` handle sentinel UUIDs.
- `version(value)` and `variant(value)` inspect the RFC 9562 version nibble and variant bits.
- `from_bytes(bytes)` formats 16 bytes (`0..=255`) into a canonical UUID.
- `v4_from_bytes(bytes)` sets RFC 4122 version 4 and variant bits on 16 caller-supplied bytes.
- `v7_from_parts(unix_ms, rand_bytes)` builds a sortable UUID v7 from a 48-bit Unix millisecond timestamp and 10 random bytes; `v7_timestamp_ms(value)` extracts that timestamp.

## Note on randomness

Ochre `0.1.0-alpha.8` does not yet expose an OS-backed cryptographic random byte generator, so `uuid` 1.0.0 intentionally avoids insecure clock-based pseudo-random generation and accepts caller-supplied bytes for `v4_from_bytes` and `v7_from_parts`.
