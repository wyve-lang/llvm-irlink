# llvm-irlink

From LLVM IR to a linked program, with the `opt`, `llc` and `rust-lld` that Rust ships. For compilers that write LLVM IR as
text: no clang, and no LLVM to build or to link against.

```
LLVM IR ──> opt ──> llc ──> rust-lld ──> program, .wasm
```

```rust
use llvm_irlink::{Build, Opt, Target, Toolchain};

let tools = Toolchain::find()?;
Build::new(Target::parse("wasm32-unknown-unknown")?)
    .opt(Opt::Size)
    .ir(ir)                      // text, or .ir_file("a.ll")
    .object_file("runtime.a")    // what is built already
    .export("add")
    .link(&tools, "add.wasm")?;
```

For compilers that are not written in Rust, the same on the command line:

```
llvm-irlink a.ll -o a.wasm --target wasm32-unknown-unknown -Oz --export add
```

## What it needs

```
rustup component add llvm-tools
rustup target add wasm32-wasip1 x86_64-unknown-linux-musl   # for their libc
```

The toolchain is that of `rustc`. `RUSTC` names another one, and `LLVM_IRLINK_SYSROOT` the folder of one. The IR has to be
for its LLVM or an earlier one: `llvm-irlink --version` says which that is.

## Targets

| Target | What is linked | From |
| --- | --- | --- |
| `wasm32-unknown-unknown` | only what is exported | any machine |
| `wasm32-wasip1` | the libc that Rust ships | any machine |
| `*-unknown-linux-musl` | the libc that Rust ships, one static file | any machine |
| `*-apple-darwin` | `libSystem`, from Apple's SDK | macOS, or `SDKROOT` |
| `*-none*` | nothing: give the linker script with `link_arg` | any machine |

What LLVM calls where a CPU has no instruction for it, such as to multiply numbers of 128 bits, comes from Rust's
`compiler_builtins`. For that the target has to be installed.

Not there: glibc and Windows.

On WebAssembly, a call that does not fit the function is an error at the link, not a trap when it is made. IR that declares
`malloc(i64)` is thus refused for `wasm32`, where `size_t` has 32 bits.

## Tests

`cargo test` runs the real tools, and what they make. It needs `node`, and the targets `wasm32-wasip1`,
`x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`.
