//! From LLVM IR to a linked program, with the tools that Rust ships: `opt`, `llc` and `rust-lld`.
//!
//! For compilers that write LLVM IR as text. No clang, no LLVM to build or to link against.
//!
//! ```no_run
//! use llvm_irlink::{Build, Opt, Target, Toolchain};
//!
//! let tools = Toolchain::find()?;
//! let ir = "define i32 @add(i32 %a, i32 %b) {\n  %c = add i32 %a, %b\n  ret i32 %c\n}\n";
//! Build::new(Target::parse("wasm32-unknown-unknown")?)
//!     .opt(Opt::Size)
//!     .ir(ir)
//!     .export("add")
//!     .link(&tools, "add.wasm")?;
//! # Ok::<(), llvm_irlink::Error>(())
//! ```

mod build;
mod error;
mod target;
mod toolchain;

pub use build::{Build, Opt};
pub use error::Error;
pub use target::{Platform, Target};
pub use toolchain::Toolchain;
