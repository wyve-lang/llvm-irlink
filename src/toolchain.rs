use crate::{Error, Target};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

/// Where the tools are: a Rust toolchain with the component `llvm-tools`.
#[derive(Clone, Debug)]
pub struct Toolchain {
    sysroot: PathBuf,
    opt: PathBuf,
    llc: PathBuf,
    lld: PathBuf,
}

const EXE: &str = env::consts::EXE_SUFFIX;

impl Toolchain {
    /// The toolchain in `LLVM_IRLINK_SYSROOT`, or else that of `RUSTC`, or of the `rustc` on the path.
    pub fn find() -> Result<Toolchain, Error> {
        if let Some(dir) = env::var_os("LLVM_IRLINK_SYSROOT").filter(|d| !d.is_empty()) {
            return Toolchain::at(PathBuf::from(dir));
        }
        let rustc = env::var_os("RUSTC").filter(|r| !r.is_empty()).unwrap_or_else(|| "rustc".into());
        let out = Command::new(&rustc)
            .args(["--print", "sysroot"])
            .output()
            .map_err(|e| Error::NoRust(format!("cannot run {}: {e}", Path::new(&rustc).display())))?;
        if !out.status.success() {
            return Err(Error::NoRust(String::from_utf8_lossy(&out.stderr).trim().into()));
        }
        Toolchain::at(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
    }

    /// The toolchain in the folder `sysroot`, the one that has `lib/rustlib`.
    pub fn at(sysroot: impl Into<PathBuf>) -> Result<Toolchain, Error> {
        let sysroot = sysroot.into();
        let rustlib = sysroot.join("lib").join("rustlib");
        // The tools are those of the host. Its folder is the one with a linker in it.
        let bin = std::fs::read_dir(&rustlib)
            .map_err(|e| Error::NoRust(format!("{}: {e}", rustlib.display())))?
            .flatten()
            .map(|d| d.path().join("bin"))
            .find(|b| b.join(format!("rust-lld{EXE}")).is_file())
            .ok_or_else(|| Error::NoRust(format!("no rust-lld in {}", rustlib.display())))?;
        let tool = |name: &str| {
            let path = bin.join(format!("{name}{EXE}"));
            if path.is_file() {
                Ok(path)
            } else {
                Err(Error::Missing { path, install: "rustup component add llvm-tools".into() })
            }
        };
        Ok(Toolchain { opt: tool("opt")?, llc: tool("llc")?, lld: tool("rust-lld")?, sysroot })
    }

    pub fn sysroot(&self) -> &Path {
        &self.sysroot
    }

    pub fn opt(&self) -> &Path {
        &self.opt
    }

    pub fn llc(&self) -> &Path {
        &self.llc
    }

    pub fn lld(&self) -> &Path {
        &self.lld
    }

    /// The version of LLVM, as `22.1.8`. IR written for a later one may not be read.
    pub fn llvm_version(&self) -> Result<String, Error> {
        let out = Command::new(&self.llc)
            .arg("--version")
            .output()
            .map_err(|e| Error::io(self.llc.display().to_string(), e))?;
        let text = String::from_utf8_lossy(&out.stdout);
        text.split("LLVM version ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .map(|v| v.split('-').next().unwrap_or(v).to_string())
            .ok_or_else(|| Error::Tool { tool: "llc", stderr: format!("no version in: {text}") })
    }

    /// A file of the libc that Rust ships for `target`.
    pub(crate) fn libc_file(&self, target: &Target, file: &str) -> Result<PathBuf, Error> {
        let path = self.sysroot.join("lib/rustlib").join(target.name()).join("lib/self-contained").join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(Error::Missing { path, install: format!("rustup target add {}", target.name()) })
        }
    }

    /// What LLVM calls where a CPU has no instruction for it, such as to multiply numbers of 128 bits: Rust's
    /// `compiler_builtins`. `None` if `target` is not installed, as programs that need none of it link without.
    pub(crate) fn builtins(&self, target: &Target) -> Option<PathBuf> {
        let lib = self.sysroot.join("lib/rustlib").join(target.name()).join("lib");
        std::fs::read_dir(lib).ok()?.flatten().map(|f| f.path()).find(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            name.starts_with("libcompiler_builtins-") && name.ends_with(".rlib")
        })
    }
}
