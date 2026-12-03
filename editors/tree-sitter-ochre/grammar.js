module.exports = grammar({
  name: "ochre",

  extras: ($) => [/\s/, $.line_comment, $.block_comment],

  conflicts: ($) => [[$._expression, $.closure_param]],

  word: ($) => $.identifier,

  rules: {
    source_file: ($) => repeat($._item),

    _item: ($) =>
      choice(
        $.import_statement,
        $.function_definition,
        $.struct_definition,
        $.enum_definition,
        $.impl_block,
        $._statement
      ),

    line_comment: (_) => token(seq("//", /.*/)),
    block_comment: (_) => token(seq("/*", /[^*]*\*+([^/*][^*]*\*+)*/, "/")),

    import_statement: ($) => seq("import", $.string),

    function_definition: ($) =>
      seq(
        "fn",
        field("name", $.identifier),
        $.parameter_list,
        optional(seq("->", $.type)),
        $.block
      ),

    parameter_list: ($) =>
      seq(
        "(",
        optional(seq($.parameter, repeat(seq(",", $.parameter)), optional(","))),
        ")"
      ),

    parameter: ($) =>
      choice("self", seq(field("name", $.identifier), ":", $.type)),

    struct_definition: ($) =>
      seq(
        "struct",
        field("name", $.type_identifier),
        "{",
        repeat(seq($.field_definition, optional(choice(",", ";")))),
        "}"
      ),

    field_definition: ($) => seq(field("name", $.identifier), ":", $.type),

    enum_definition: ($) =>
      seq(
        "enum",
        field("name", $.type_identifier),
        "{",
        repeat(seq($.variant_definition, optional(choice(",", ";")))),
        "}"
      ),

    variant_definition: ($) =>
      seq(
        field("name", $.type_identifier),
        optional(seq("(", $.type, repeat(seq(",", $.type)), optional(","), ")"))
      ),

    impl_block: ($) =>
      seq(
        "impl",
        field("target", $.type_identifier),
        "{",
        repeat($.function_definition),
        "}"
      ),

    type: ($) =>
      prec.left(
        choice(
          $.builtin_type,
          $.type_identifier,
          seq("List", "<", $.type, ">"),
          seq("Map", "<", $.type, ",", $.type, ">"),
          seq("Task", "<", $.type, ">"),
          seq("Channel", "<", $.type, ">"),
          prec(2, seq($.type, "?")),
          prec(1, seq($.type, "!", $.type))
        )
      ),

    builtin_type: (_) =>
      choice("Int", "Float", "Bool", "Str", "Void"),

    block: ($) => seq("{", repeat($._statement), "}"),

    _statement: ($) =>
      choice(
        $.let_statement,
        $.return_statement,
        $.while_statement,
        $.for_statement,
        "break",
        "continue",
        $._expression,
        ";"
      ),

    let_statement: ($) =>
      seq(
        choice("let", "var"),
        field("name", $.identifier),
        optional(seq(":", $.type)),
        "=",
        $._expression
      ),

    return_statement: ($) => prec.right(seq("return", optional($._expression))),

    while_statement: ($) => seq("while", $._expression, $.block),

    for_statement: ($) =>
      seq("for", field("var", $.identifier), "in", $._expression, $.block),

    _expression: ($) =>
      choice(
        $.if_expression,
        $.match_expression,
        $.spawn_expression,
        $.closure_expression,
        $.call_expression,
        $.field_expression,
        $.index_expression,
        $.binary_expression,
        $.unary_expression,
        $.try_expression,
        $.list_literal,
        $.map_literal,
        $.parenthesized_expression,
        $.block,
        $.string,
        $.raw_string,
        $.number,
        $.boolean,
        $.builtin_variant,
        $.type_identifier,
        $.identifier
      ),

    if_expression: ($) =>
      prec.right(
        seq(
          "if",
          $._expression,
          $.block,
          optional(seq("else", choice($.if_expression, $.block)))
        )
      ),

    match_expression: ($) =>
      seq(
        "match",
        $._expression,
        "{",
        repeat(seq($.match_arm, optional(","))),
        "}"
      ),

    match_arm: ($) => seq($._expression, "=>", $._expression),

    spawn_expression: ($) => seq("spawn", $.block),

    closure_expression: ($) =>
      prec.right(
        seq(
          "(",
          optional(
            seq(
              $.closure_param,
              repeat(seq(",", $.closure_param)),
              optional(",")
            )
          ),
          ")",
          optional(seq("->", $.type)),
          "=>",
          $._expression
        )
      ),

    closure_param: ($) =>
      seq($.identifier, optional(seq(":", $.type))),

    call_expression: ($) =>
      prec(
        10,
        seq(
          field("function", $._expression),
          "(",
          optional(
            seq($._expression, repeat(seq(",", $._expression)), optional(","))
          ),
          ")"
        )
      ),

    field_expression: ($) =>
      prec(11, seq($._expression, ".", field("field", $.identifier))),

    index_expression: ($) => prec(10, seq($._expression, "[", $._expression, "]")),

    try_expression: ($) => prec(11, seq($._expression, "?")),

    unary_expression: ($) => prec(9, seq(choice("-", "!"), $._expression)),

    binary_expression: ($) =>
      prec.left(
        5,
        seq(
          $._expression,
          choice(
            "+",
            "-",
            "*",
            "/",
            "%",
            "==",
            "!=",
            "<",
            "<=",
            ">",
            ">=",
            "&&",
            "||",
            "??",
            "..",
            "=",
            "+=",
            "-=",
            "*=",
            "/="
          ),
          $._expression
        )
      ),

    list_literal: ($) =>
      seq(
        "[",
        optional(
          seq($._expression, repeat(seq(",", $._expression)), optional(","))
        ),
        "]"
      ),

    map_literal: ($) =>
      seq(
        "#{",
        optional(
          seq($.map_entry, repeat(seq(",", $.map_entry)), optional(","))
        ),
        "}"
      ),

    map_entry: ($) => seq($._expression, ":", $._expression),

    parenthesized_expression: ($) => seq("(", $._expression, ")"),

    string: ($) =>
      seq(
        '"',
        repeat(
          choice(
            $.escape_sequence,
            $.interpolation,
            token.immediate(prec(1, /[^"\\{]+/))
          )
        ),
        '"'
      ),

    escape_sequence: (_) => token.immediate(/\\./),

    interpolation: ($) => seq("{", $._expression, "}"),

    raw_string: (_) => token(seq("'", /[^']*/, "'")),

    number: (_) => token(/\d[\d_]*(\.\d[\d_]*)?/),

    boolean: (_) => choice("true", "false"),

    builtin_variant: (_) => choice("Ok", "Err", "Some", "None"),

    type_identifier: (_) => /[A-Z][A-Za-z0-9_]*/,

    identifier: (_) => /[a-z_][A-Za-z0-9_]*/,
  },
});
