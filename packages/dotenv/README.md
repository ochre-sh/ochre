# dotenv

Parse and load `.env` configuration files in Ochre.

## Install

```sh
ochre add dotenv
```

## Use

```ochre
import "@dotenv"

let cfg = dotenv.parse("APP_NAME=Ochre\nPORT=8080\n")
match cfg {
    Ok(values) => {
        say(dotenv.get(values, "APP_NAME", "unknown"))
        say(dotenv.get(values, "PORT", "3000"))
    },
    Err(msg) => say("Config error: {msg}"),
}
```

## API

- `parse(text)` parses `.env` text into a `Map<String, String>`, supporting `#` comments, `export KEY=VALUE`, single-quoted literals, double-quoted escapes (`\n`, `\r`, `\t`, `\"`, `\\`), inline `#` comments, and CRLF/LF line endings.
- `load(path)` reads a `.env` file from disk and parses it.
- `get(values, key, fallback)` looks up a key with a default fallback string.
