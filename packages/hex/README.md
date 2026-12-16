# hex

Encode, decode and validate hexadecimal bytes and integers in pure Ochre.

## Install

```sh
ochre add hex
```

## Use

```ochre
import "@hex"

say(hex.encode_bytes([79, 99, 104, 114, 101]))
say(hex.decode_bytes("4f63687265"))
say(hex.from_int(255, 4))
say(hex.to_int("deadbeef"))
```

## API

- `is_valid(text)` returns `true` for non-empty ASCII hexadecimal strings.
- `encode_byte(n)` formats a byte in `0..=255` as two lowercase hex digits.
- `encode_bytes(bytes)` encodes a list of bytes (`0..=255`) into lowercase hex.
- `decode_bytes(text)` decodes an even-length hex string (case-insensitive) into bytes.
- `from_int(n, width)` encodes a non-negative integer as lowercase hex zero-padded to at least `width` characters.
- `to_int(text)` parses up to 15 hexadecimal digits (60-bit non-negative range) into an `Int`.
