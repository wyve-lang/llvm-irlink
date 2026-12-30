use crate::{Error, Platform, Target, Toolchain};
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

/// How much to optimize, and for what.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Opt {
    /// Not at all: the shortest build.
    None,
    /// `O2`.
    #[default]
    Speed,
    /// `O3`: longer builds and more code, at times faster.
    MoreSpeed,
    /// The smallest code: `O2` with `minsize` on every function, as `opt` of LLVM 23 knows no `Oz`.
    Size,
}

impl Opt {
    fn passes(self) -> &'static str {
        match self {
            Opt::None => "default<O0>",
            Opt::Speed | Opt::Size => "default<O2>",
            Opt::MoreSpeed => "default<O3>",
        }
    }

    fn llc(self) -> &'static str {
        match self {
            Opt::None => "-O0",
            Opt::MoreSpeed => "-O3",
            _ => "-O2",
        }
    }
}

enum Input {
    Text(String),
    IrFile(PathBuf),
    Object(PathBuf),
}

/// One program: what goes in, and for what target.
#[must_use = "nothing is built before `link` or `object`"]
pub struct Build {
    target: Target,
    opt: Opt,
    cpu: Option<String>,
    features: Option<String>,
    macos: String,
    inputs: Vec<Input>,
    exports: Vec<String>,
    link_args: Vec<OsString>,
}

impl Build {
    pub fn new(target: Target) -> Build {
        Build {
            target,
            opt: Opt::default(),
            cpu: None,
            features: None,
            macos: "11.0".into(),
            inputs: Vec::new(),
            exports: Vec::new(),
            link_args: Vec::new(),
        }
    }

    pub fn opt(mut self, opt: Opt) -> Build {
        self.opt = opt;
        self
    }

    /// The CPU by LLVM's name, such as `apple-m1`, or `native` for this machine.
    pub fn cpu(mut self, cpu: impl Into<String>) -> Build {
        self.cpu = Some(cpu.into());
        self
    }

    /// Features as LLVM writes them, such as `+simd128,+bulk-memory`.
    pub fn features(mut self, features: impl Into<String>) -> Build {
        self.features = Some(features.into());
        self
    }

    /// The oldest macOS that the program is for. Otherwise 11.0.
    pub fn macos(mut self, version: impl Into<String>) -> Build {
        self.macos = version.into();
        self
    }

    /// Add a module of IR, as text.
    pub fn ir(mut self, text: impl Into<String>) -> Build {
        self.inputs.push(Input::Text(text.into()));
        self
    }

    /// Add a module of IR from a file, `.ll` or `.bc`.
    pub fn ir_file(mut self, path: impl Into<PathBuf>) -> Build {
        self.inputs.push(Input::IrFile(path.into()));
        self
    }

    /// Add an object file or an archive, such as a runtime that is built already.
    pub fn object_file(mut self, path: impl Into<PathBuf>) -> Build {
        self.inputs.push(Input::Object(path.into()));
        self
    }

    /// Keep a function, and let the world outside see it.
    pub fn export(mut self, symbol: impl Into<String>) -> Build {
        self.exports.push(symbol.into());
        self
    }

    /// Hand a word to the linker as it is. It comes after all others.
    pub fn link_arg(mut self, arg: impl Into<OsString>) -> Build {
        self.link_args.push(arg.into());
        self
    }

    /// Compile the one module of IR to an object file, and do not link.
    pub fn object(&self, tools: &Toolchain, out: impl AsRef<Path>) -> Result<(), Error> {
        match self.inputs.as_slice() {
            [input @ (Input::Text(_) | Input::IrFile(_))] => self.compile(tools, input, out.as_ref()),
            _ => Err(Error::Target("an object file is made of exactly one module of IR".into())),
        }
    }

    /// Compile all modules and link the program.
    pub fn link(&self, tools: &Toolchain, out: impl AsRef<Path>) -> Result<(), Error> {
        let dir = TempDir::new()?;
        let mut objects = Vec::new();
        for (k, input) in self.inputs.iter().enumerate() {
            objects.push(match input {
                Input::Object(path) => path.clone(),
                _ => {
                    let path = dir.0.join(format!("{k}.o"));
                    self.compile(tools, input, &path)?;
                    path
                }
            });
        }
        let personality = dir.0.join("personality.ld");
        std::fs::write(&personality, NO_PERSONALITY).map_err(|e| Error::io(personality.display().to_string(), e))?;
        let args = self.linker_args(tools, &objects, personality, out.as_ref())?;
        let mut lld = Command::new(tools.lld());
        lld.args(args);
        run("rust-lld", lld, b"").map(drop)
    }

    /// `opt`, then `llc`. The module between them never touches the disk.
    fn compile(&self, tools: &Toolchain, input: &Input, out: &Path) -> Result<(), Error> {
        let mut machine = vec![format!("-mtriple={}", self.target.triple(&self.macos))];
        machine.extend(self.cpu.iter().map(|c| format!("-mcpu={c}")));
        machine.extend(self.features.iter().map(|f| format!("-mattr={f}")));
        let wasi = self.target.platform() == Platform::Wasi;

        let mut opt = Command::new(tools.opt());
        opt.arg(format!("-passes={}", self.opt.passes())).args(&machine).args(["-o", "-", "-"]);
        if self.opt == Opt::Size {
            opt.args(["-force-attribute=optsize", "-force-attribute=minsize"]);
        }
        if wasi {
            opt.arg("-S");
        }
        let mut module = match input {
            Input::Text(text) => run("opt", opt, text.as_bytes())?,
            Input::IrFile(path) | Input::Object(path) => {
                let ir = std::fs::read(path).map_err(|e| Error::io(path.display().to_string(), e))?;
                run("opt", opt, &ir)?
            }
        };
        if wasi {
            module.extend_from_slice(wasi_entry(&module));
        }

        let mut llc = Command::new(tools.llc());
        llc.args(["-filetype=obj", "-function-sections", "-data-sections", self.opt.llc()]);
        if self.target.platform() == Platform::MacOs {
            llc.arg("-relocation-model=pic");
        }
        llc.args(&machine).arg("-o").arg(out).arg("-");
        run("llc", llc, &module).map(drop)
    }

    /// The names of functions are for reading, and not small.
    fn wasm_strip(&self) -> &'static str {
        if self.opt == Opt::Size {
            "--strip-all"
        } else {
            "--strip-debug"
        }
    }

    fn linker_args(
        &self,
        tools: &Toolchain,
        objects: &[PathBuf],
        personality: PathBuf,
        out: &Path,
    ) -> Result<Vec<OsString>, Error> {
        let mut args: Vec<OsString> = Vec::new();
        let libc = |file: &str| tools.libc_file(&self.target, file).map(OsString::from);
        let objects = objects.iter().map(OsString::from);
        let builtins = tools.builtins(&self.target).map(OsString::from);
        match self.target.platform() {
            // A call that does not fit the function is only a warning to the linker, and ends the program when it is made.
            Platform::Wasm => {
                args.extend(
                    ["-flavor", "wasm", "--no-entry", "--gc-sections", self.wasm_strip(), "--fatal-warnings"]
                        .map(Into::into),
                );
                if self.target.arch == "wasm64" {
                    args.push("-mwasm64".into());
                }
                args.extend(WASM_STACK.map(Into::into));
                args.extend(self.exports.iter().map(|e| format!("--export={e}").into()));
                args.extend(objects.chain(builtins));
            }
            Platform::Wasi => {
                args.extend(
                    ["-flavor", "wasm", "--gc-sections", self.wasm_strip(), "--fatal-warnings"].map(Into::into),
                );
                args.extend(WASM_STACK.map(Into::into));
                args.extend(self.exports.iter().map(|e| format!("--export={e}").into()));
                args.push(libc("crt1-command.o")?);
                args.extend(objects);
                args.push(libc("libc.a")?);
                args.extend(builtins);
            }
            Platform::MacOs => {
                args.extend(["-flavor", "darwin", "-arch", self.target.apple_arch()].map(Into::into));
                args.extend(["-platform_version", "macos", &self.macos, &self.macos].map(Into::into));
                args.extend(["-syslibroot".into(), sdk()?, "-dead_strip".into()]);
                for e in &self.exports {
                    args.extend(["-exported_symbol".into(), format!("_{e}").into()]);
                }
                args.extend(objects);
                args.push("-lSystem".into());
            }
            Platform::LinuxMusl => {
                args.extend(["-flavor", "gnu", "-static", "--gc-sections", "--eh-frame-hdr"].map(Into::into));
                args.extend(self.exports.iter().map(|e| format!("--undefined={e}").into()));
                args.extend([libc("crt1.o")?, libc("crti.o")?]);
                args.extend(objects);
                args.push(libc("libc.a")?);
                args.extend(builtins);
                args.push(personality.into());
                args.push(libc("crtn.o")?);
            }
            Platform::Bare => {
                args.extend(["-flavor", "gnu", "-static", "--gc-sections"].map(Into::into));
                args.extend(self.exports.iter().map(|e| format!("--undefined={e}").into()));
                args.extend(objects.chain(builtins));
                args.push(personality.into());
            }
        }
        args.extend(["-o".into(), out.into()]);
        args.extend(self.link_args.iter().cloned());
        Ok(args)
    }
}

/// As Rust has it. The linker gives 64 KB otherwise, and may put it behind the data, which a deep recursion then writes over;
/// before the data it runs into the start of the memory, and stops.
const WASM_STACK: [&str; 3] = ["--stack-first", "-z", "stack-size=1048576"];

/// Rust's `compiler_builtins` names what handles a panic, which belongs to Rust's `std`, and never comes to it. As a script
/// for the linker: if nothing else that is linked has it, it is nowhere.
const NO_PERSONALITY: &str = "PROVIDE(rust_eh_personality = 0);\n";

/// The entry that the libc of WASI looks for. WebAssembly has no calls with too many arguments, so clang gives `main` a name
/// that says whether it takes any. Here a function with that name calls it. `module` is text as `opt` writes it, where the
/// head of a definition is on one line.
fn wasi_entry(module: &[u8]) -> &'static [u8] {
    let text = String::from_utf8_lossy(module);
    let head = text.lines().find(|l| l.starts_with("define ") && l.contains(" i32 @main("));
    match head {
        Some(l) if l.contains("@main()") => b"\ndefine i32 @__main_void() {\n  %r = call i32 @main()\n  ret i32 %r\n}\n",
        Some(_) => {
            b"\ndefine i32 @__main_argc_argv(i32 %c, ptr %v) {\n  %r = call i32 @main(i32 %c, ptr %v)\n  ret i32 %r\n}\n"
        }
        None => b"",
    }
}

/// Run a tool with `input` for it to read, and take what it writes.
fn run(tool: &'static str, mut command: Command, input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::io(command.get_program().to_string_lossy(), e))?;
    let mut stdin = child.stdin.take().expect("piped");
    let done = thread::scope(|s| {
        // A tool that stops early closes the pipe. What it says on stderr is the error, not this.
        s.spawn(move || {
            let _ = stdin.write_all(input);
        });
        child.wait_with_output()
    })
    .map_err(|e| Error::io(tool, e))?;
    if done.status.success() {
        Ok(done.stdout)
    } else {
        Err(Error::Tool { tool, stderr: String::from_utf8_lossy(&done.stderr).into() })
    }
}

/// Apple's SDK: `SDKROOT`, or what `xcrun` says.
fn sdk() -> Result<OsString, Error> {
    if let Some(dir) = std::env::var_os("SDKROOT").filter(|d| !d.is_empty()) {
        return Ok(dir);
    }
    let missing = || Error::Missing { path: "the macOS SDK".into(), install: "xcode-select --install".into() };
    let out = Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-path"]).output().map_err(|_| missing())?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && !path.is_empty() {
        Ok(path.into())
    } else {
        Err(missing())
    }
}

/// A folder of our own, gone when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<TempDir, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos());
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("llvm-irlink-{}-{n}-{nanos}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(TempDir(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Error::io(dir.display().to_string(), e)),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
