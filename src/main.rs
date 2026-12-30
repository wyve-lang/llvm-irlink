//! `llvm-irlink` on the command line, for compilers that are not written in Rust.

use llvm_irlink::{Build, Error, Opt, Target, Toolchain};
use std::process::ExitCode;

const USAGE: &str = "\
usage: llvm-irlink <file.ll|.bc|.o|.a> ... -o <out> [options]
  --target <name>    as Rust names it; otherwise this machine
  -O0 | -O2 | -O3 | -Oz
  -c                 make an object file, do not link
  --export <symbol>
  --cpu <name>  --features <+a,-b>  --macos <version>
  --link-arg <word>  handed to the linker as it is
  --version          of llvm-irlink and of LLVM";

fn main() -> ExitCode {
    match run(std::env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("llvm-irlink: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let (mut files, mut out, mut target, mut object) = (Vec::new(), None, None, false);
    let mut set: Vec<Box<dyn FnOnce(Build) -> Build>> = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--version" => {
                println!("llvm-irlink {}", env!("CARGO_PKG_VERSION"));
                println!("LLVM {}", Toolchain::find()?.llvm_version()?);
                return Ok(());
            }
            "-o" => out = Some(value()?),
            "-c" => object = true,
            "-O0" => set.push(Box::new(|b| b.opt(Opt::None))),
            "-O2" => set.push(Box::new(|b| b.opt(Opt::Speed))),
            "-O3" => set.push(Box::new(|b| b.opt(Opt::MoreSpeed))),
            "-Oz" => set.push(Box::new(|b| b.opt(Opt::Size))),
            "--target" => target = Some(Target::parse(&value()?)?),
            "--export" => {
                let v = value()?;
                set.push(Box::new(|b| b.export(v)))
            }
            "--cpu" => {
                let v = value()?;
                set.push(Box::new(|b| b.cpu(v)))
            }
            "--features" => {
                let v = value()?;
                set.push(Box::new(|b| b.features(v)))
            }
            "--macos" => {
                let v = value()?;
                set.push(Box::new(|b| b.macos(v)))
            }
            "--link-arg" => {
                let v = value()?;
                set.push(Box::new(|b| b.link_arg(v)))
            }
            a if a.starts_with('-') => return Err(format!("unknown option {a}\n{USAGE}").into()),
            _ => files.push(arg),
        }
    }
    let out = out.ok_or(USAGE)?;
    if files.is_empty() {
        return Err(USAGE.into());
    }
    let target = target.map_or_else(Target::host, Ok::<_, Error>)?;
    let mut build = set.into_iter().fold(Build::new(target), |b, f| f(b));
    for f in files {
        let ir = f.ends_with(".ll") || f.ends_with(".bc");
        build = if ir { build.ir_file(f) } else { build.object_file(f) };
    }
    let tools = Toolchain::find()?;
    if object {
        build.object(&tools, out)?
    } else {
        build.link(&tools, out)?
    }
    Ok(())
}
