use ochre_diagnostics::{Diagnostic, Span};
use ochre_syntax::ast::Program;
use ochre_types::TypeChecker;
use ochre_vm::bytecode::Op;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    Vm,
    Native,
    Wasm,
}

const HOST: &[(&str, &str)] = &[
    ("clock", "pass a timestamp as an argument"),
    ("sleep", "remove the delay"),
    ("input", "pass a string as an argument"),
    ("read_line", "pass a string as an argument"),
    ("http_serve", "run the request handler directly"),
];

pub fn table() -> String {
    let names = HOST
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    format!("Target   Compatibility\nvm       CLI bytecode and host services\nnative   Host object code, limited language subset\nwasm     Single file, temporary files, no imports or spawn\n         Unavailable built-ins: {names}\n\nochre check main.och --target wasm")
}

impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Self::Vm => "vm",
            Self::Native => "native",
            Self::Wasm => "wasm",
        }
    }
    pub fn check(
        self,
        program: &Program,
        checker: &TypeChecker,
        imports: &[(Span, PathBuf)],
    ) -> Vec<Diagnostic> {
        if self == Self::Native {
            return ochre_codegen::compile_to_object(program)
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|mut d| {
                    d.help.get_or_insert_with(|| {
                        "Use the VM with ochre run for the full language.".into()
                    });
                    d.with_code("E0301")
                })
                .collect();
        }
        let compiled = ochre_vm::compile_checked(program, checker);
        if self == Self::Vm {
            return vec![];
        }
        let mut errors: Vec<_> = imports
            .iter()
            .filter(|(s, _)| s.file_id == 0)
            .map(|(span, _)| {
                Diagnostic::error("the wasm playground accepts a single file", *span)
                    .with_code("E0302")
                    .with_help("Inline the imported definitions or use the CLI VM.")
            })
            .collect();
        // Script declarations shadow host globals, including in function bodies.
        let mut globals = std::collections::HashSet::new();
        for chunk in
            std::iter::once(&compiled.script).chain(compiled.functions.iter().map(|f| &f.chunk))
        {
            for (op, span) in chunk.code.iter().zip(&chunk.spans) {
                let (operation, help) = match op {
                    Op::Spawn(..) => ("spawn", "run the work synchronously"),
                    Op::SetGlobal(name) if std::ptr::eq(chunk, &compiled.script) => {
                        globals.insert(name);
                        continue;
                    }
                    Op::GetGlobal(name)
                        if !compiled.fn_indices.contains_key(name) && !globals.contains(name) =>
                    {
                        let Some(&pair) = HOST.iter().find(|(n, _)| n == name) else {
                            continue;
                        };
                        pair
                    }
                    _ => continue,
                };
                errors.push(
                    Diagnostic::error(format!("`{operation}` is unavailable on wasm"), *span)
                        .with_code("E0303")
                        .with_help(format!("{help} or use the CLI VM.")),
                );
            }
        }
        errors
    }
}
