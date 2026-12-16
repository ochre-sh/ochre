# csv

Parse and stringify RFC 4180 CSV tables and header-mapped records in Ochre.

## Install

```sh
ochre add csv
```

## Use

```ochre
import "@csv"

let records = csv.parse_records("name,city\nAma,Accra\nKofi,Kumasi\n")
say(records)

let out = csv.stringify([["name", "note"], ["Ama", "Builds, ships"]])
say(out)
```

## API

- `parse(text)` parses RFC 4180 CSV text (including CRLF/LF, quoted fields, escaped `""` quotes, and embedded commas/newlines) into `List<List<String>>`.
- `parse_records(text)` uses the first row as column headers and returns `List<Map<String, String>>`, failing if any row has a mismatched column count.
- `stringify(rows)` formats `List<List<String>>` back to CSV, automatically quoting fields containing `,`, `"`, `\n`, or `\r`.
