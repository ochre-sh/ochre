; Comments
(line_comment) @comment
(block_comment) @comment

; Strings & Interpolation
(string) @string
(raw_string) @string
(escape_sequence) @string.escape
(interpolation "{" @punctuation.special "}" @punctuation.special)

; Literals
(number) @number
(boolean) @boolean
(builtin_variant) @constructor

; Types
(builtin_type) @type.builtin
(type_identifier) @type

; Functions & Calls
(function_definition name: (identifier) @function)
(call_expression function: (identifier) @function)
(call_expression function: (field_expression field: (identifier) @function.method))

; Fields & Parameters
(field_definition name: (identifier) @property)
(field_expression field: (identifier) @property)
(parameter name: (identifier) @variable.parameter)
(closure_param (identifier) @variable.parameter)

; Keywords
[
  "fn"
  "let"
  "var"
  "struct"
  "enum"
  "impl"
  "import"
  "match"
  "if"
  "else"
  "while"
  "for"
  "in"
  "return"
  "break"
  "continue"
  "spawn"
] @keyword

"self" @variable.special

; Operators & Punctuation
[
  "+"
  "-"
  "*"
  "/"
  "%"
  "=="
  "!="
  "<"
  "<="
  ">"
  ">="
  "&&"
  "||"
  "!"
  "?"
  "??"
  ".."
  "->"
  "=>"
  "="
  "+="
  "-="
  "*="
  "/="
] @operator

[
  "("
  ")"
  "{"
  "}"
  "["
  "]"
  "#{"
] @punctuation.bracket

[
  ","
  ":"
  ";"
  "."
] @punctuation.delimiter
