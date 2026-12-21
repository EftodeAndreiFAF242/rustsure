//! Each guide becomes the documentation of a module, so `cargo test --doc` compiles
//! and runs its ```rust blocks. An example that stops working fails CI.

macro_rules! guides {
    ($($name:ident = $file:literal;)*) => {$(
        #[doc = include_str!(concat!("../../skills/rustsure/references/", $file))]
        pub mod $name {}
    )*};
}

guides! {
    async_tokio = "async.md";
    cli = "cli.md";
    compiler_errors = "compiler-errors.md";
    design = "design.md";
    low_level = "low-level.md";
    performance = "performance.md";
    port_from_python = "port-from-python.md";
    port_from_typescript = "port-from-typescript.md";
    silent_bugs = "silent-bugs.md";
    testing = "testing.md";
    web_backend = "web-backend.md";
}
