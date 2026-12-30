use ochre_types::Type;
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Method {
    pub receiver: &'static str,
    pub name: &'static str,
    pub arity: usize,
    pub example: String,
    pub note: &'static str,
}

pub(super) fn catalog() -> Vec<Method> {
    let mut methods = vec![];
    for (receiver, ty, sample) in [
        ("Str", Type::Str, r#""blue sky""#),
        ("List", Type::List(Box::new(Type::Int)), "[3, 1, 3]"),
        (
            "Map",
            Type::Map(Box::new(Type::Str), Box::new(Type::Int)),
            r#"#{"blue": 1}"#,
        ),
    ] {
        for &(name, arity) in ty.value_methods() {
            let (args, note) = match name {
                "min" | "max" => ("", "Returns an optional value for Int, Float or Str lists. Empty lists yield None. Use ?? for a fallback."),
                "sort" => ("", "Sort a list of Int, Float or Str values."),
                "sum" => ("", "Add the values of an Int or Float list."),
                "first" | "last" => ("", "Return an optional element. Empty lists yield None."),
                "unique" => ("", "Remove duplicate values."),
                "reverse" => ("", "Return elements in reverse order."),
                "len" => ("", "Count Unicode scalars, elements or keys."),
                "is_empty" => ("", "Test whether the length is zero."),
                "join" => (r#"", ""#, "Join a list of strings using a separator."),
                "push" => ("7", "Return a list with one new element at the end."),
                "contains" if receiver == "List" => ("1", "Test for an element."),
                "contains" if receiver == "Map" => (r#""blue""#,"Test for a key."),
                "map" => ("n => n * 2", "Transform each element."),
                "filter" => ("n => n > 1", "Keep matching elements."),
                "find" => ("n => n > 1", "Return the first match or None."),
                "any" | "all" => ("n => n > 1", "Test a predicate against the elements."),
                "reduce" => ("0, (acc, n) => acc + n", "Combine elements from an initial accumulator."),
                "upper" | "lower" => ("", "Change text case."),
                "replace" => (r#""blue", "red""#,"Replace matching text."),
                "slice" => ("0, 4", super::note(name).unwrap()),
                "trim" => ("", super::note(name).unwrap()),
                "split" | "split_once" => (r#"" ""#, super::note(name).unwrap()),
                "ends_with" | "strip_suffix" => (r#""sky""#, super::note(name).unwrap()),
                _ => (r#""blue""#, super::note(name).unwrap_or("See ochre guide std.")),
            };
            let sample = if name == "join" {
                r#"["blue", "sky"]"#
            } else {
                sample
            };
            methods.push(Method {
                receiver,
                name,
                arity,
                example: format!("{sample}.{name}({args})"),
                note,
            });
        }
    }
    methods
}
