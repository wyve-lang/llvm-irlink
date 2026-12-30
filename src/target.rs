use crate::Error;

/// What decides how to link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Platform {
    /// WebAssembly with no system: only what is exported.
    Wasm,
    /// WebAssembly with WASI preview 1, and the libc that Rust ships for it.
    Wasi,
    /// macOS. The system library comes from Apple's SDK.
    MacOs,
    /// Linux with musl, linked statically, with the libc that Rust ships.
    LinuxMusl,
    /// ELF with no system. The start and the linker script are the caller's.
    Bare,
}

/// A target, by the name that Rust has for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    name: String,
    pub(crate) arch: String,
    platform: Platform,
}

impl Target {
    /// Read a name as `rustc --print target-list` writes it.
    pub fn parse(name: &str) -> Result<Target, Error> {
        let parts: Vec<&str> = name.split('-').collect();
        let platform = match parts.as_slice() {
            ["wasm32" | "wasm64", "unknown", "unknown"] => Platform::Wasm,
            ["wasm32", "wasip1"] => Platform::Wasi,
            ["aarch64" | "x86_64", "apple", "darwin"] => Platform::MacOs,
            [_, _, "linux", "musl"] => Platform::LinuxMusl,
            [_, "none"] | [_, "none", _] | [_, "unknown", "none"] | [_, "unknown", "none", _] => Platform::Bare,
            [_, _, "linux", "gnu"] => {
                return Err(Error::Target(format!(
                    "{name}: glibc does not come with Rust. Use {}-unknown-linux-musl, which makes one static file",
                    parts[0]
                )))
            }
            _ => return Err(Error::Target(format!("{name}: not a target that llvm-irlink can link for"))),
        };
        Ok(Target { name: name.into(), arch: parts[0].into(), platform })
    }

    /// The target that programs for this machine are built for.
    pub fn host() -> Result<Target, Error> {
        let arch = std::env::consts::ARCH;
        match std::env::consts::OS {
            "macos" => Target::parse(&format!("{arch}-apple-darwin")),
            "linux" => Target::parse(&format!("{arch}-unknown-linux-musl")),
            os => Err(Error::Target(format!("{arch} {os}: not a system that llvm-irlink can link for"))),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// The triple for LLVM. Apple's holds the oldest system that the program is for.
    pub(crate) fn triple(&self, macos: &str) -> String {
        match self.platform {
            Platform::MacOs => format!("{}-apple-macosx{macos}", self.apple_arch()),
            _ => self.name.clone(),
        }
    }

    /// Apple's name for the CPU.
    pub(crate) fn apple_arch(&self) -> &str {
        if self.arch == "aarch64" {
            "arm64"
        } else {
            &self.arch
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (name, platform) in [
            ("wasm32-unknown-unknown", Platform::Wasm),
            ("wasm32-wasip1", Platform::Wasi),
            ("aarch64-apple-darwin", Platform::MacOs),
            ("x86_64-unknown-linux-musl", Platform::LinuxMusl),
            ("aarch64-unknown-none", Platform::Bare),
            ("riscv64gc-unknown-none-elf", Platform::Bare),
            ("thumbv7em-none-eabihf", Platform::Bare),
        ] {
            assert_eq!(Target::parse(name).unwrap().platform(), platform, "{name}");
        }
    }

    #[test]
    fn glibc_names_the_way_out() {
        let e = Target::parse("x86_64-unknown-linux-gnu").unwrap_err().to_string();
        assert!(e.contains("x86_64-unknown-linux-musl"), "{e}");
        assert!(Target::parse("x86_64-pc-windows-msvc").is_err());
    }
}
