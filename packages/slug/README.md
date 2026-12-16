# slug

Create short, predictable URL segments for articles, product pages and documentation headings.

## Install

```sh
ochre add slug
```

## Use

```ochre
import "@slug"

say(slug.make("Hello, Ochre 8!"))
say(slug.is_valid("hello-ochre-8"))
```

This prints hello-ochre-8 and true.

## Rules

make(title) lowercases ASCII letters, keeps digits and replaces each run of other characters with a single hyphen. Leading and trailing separators disappear.

is_valid(value) accepts only nonempty strings that already follow these rules.

## Before saving a URL

Non-ASCII characters act as separators. There is no transliteration. A title without ASCII letters or digits produces an empty string. Choose a fallback for empty results and check for duplicates before saving.
