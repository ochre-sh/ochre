# query

Percent-encode URL components and parse or build query strings in Ochre.

## Install

```sh
ochre add query
```

## Use

```ochre
import "@query"

let params = query.parse("?q=ochre+lang&page=2")
say(params)

let encoded = query.build(#{ "q": "hello world", "page": "2" })
say(encoded)
```

## API

- `encode_component(text)` percent-encodes ASCII characters outside the RFC 3986 unreserved set (`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`).
- `decode_component(text)` decodes `%XX` escapes and `+` spaces, returning `Err` on malformed escapes.
- `parse(raw)` strips an optional leading `?`, splits on `&`, and decodes each `key=value` pair into a `Map<String, String>`.
- `build(params)` encodes a `Map<String, String>` into a deterministically sorted `k=v&...` query string.
