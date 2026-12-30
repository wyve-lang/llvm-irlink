//! With the real tools. Needs `llvm-tools`, the targets named below, and `node` to run WebAssembly.

use llvm_irlink::{Build, Error, Opt, Target, Toolchain};
use std::{fs, path::PathBuf, process::Command};

const ADD: &str = "define i32 @add(i32 %a, i32 %b) {\n  %c = add i32 %a, %b\n  ret i32 %c\n}\n";
const HELLO: &str = include_str!("ir/hello.ll");

fn tools() -> Toolchain {
    Toolchain::find().unwrap()
}

fn target(name: &str) -> Target {
    Target::parse(name).unwrap()
}

fn out(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn node(script: &str, args: &[&str]) -> (String, Option<i32>) {
    let ran = Command::new("node").args(["--no-warnings", "-e", script]).args(args).output().expect("node");
    assert!(ran.stderr.is_empty(), "{}", String::from_utf8_lossy(&ran.stderr));
    (String::from_utf8(ran.stdout).unwrap(), ran.status.code())
}

const RUN_WASI: &str = r#"
const { WASI } = require("wasi");
const [file, ...args] = process.argv.slice(1);
const wasi = new WASI({ version: "preview1", args });
WebAssembly.instantiate(require("fs").readFileSync(file), wasi.getImportObject())
  .then(m => process.exit(wasi.start(m.instance)));
"#;

#[test]
fn wasm_with_an_export() {
    let path = out("add.wasm");
    Build::new(target("wasm32-unknown-unknown")).opt(Opt::Size).ir(ADD).export("add").link(&tools(), &path).unwrap();
    let script = r#"WebAssembly.instantiate(require("fs").readFileSync(process.argv[1]))
        .then(m => console.log(m.instance.exports.add(2, 40)))"#;
    assert_eq!(node(script, &[path.to_str().unwrap()]).0, "42\n");
    assert!(fs::metadata(&path).unwrap().len() < 100);
}

#[test]
fn wasi_program_with_a_plain_main() {
    let path = out("hello.wasm");
    Build::new(target("wasm32-wasip1")).ir(HELLO).link(&tools(), &path).unwrap();
    assert_eq!(node(RUN_WASI, &[path.to_str().unwrap(), "hello"]), ("hello from irlink\n".into(), Some(7)));
}

#[test]
fn wasi_program_with_arguments() {
    let path = out("args.wasm");
    let ir = "define i32 @main(i32 %argc, ptr %argv) {\n  ret i32 %argc\n}\n";
    Build::new(target("wasm32-wasip1")).ir(ir).link(&tools(), &path).unwrap();
    assert_eq!(node(RUN_WASI, &[path.to_str().unwrap(), "a", "b", "c"]).1, Some(3));
}

/// 1,000 calls of 512 bytes each: more than the 64 KB that the linker gives by itself.
#[test]
fn a_deep_recursion_leaves_the_data_alone() {
    let ir = "@data = global [4096 x i32] zeroinitializer
define i32 @deep(i32 %n) noinline {
  %room = alloca [128 x i32]
  store volatile i32 -1, ptr %room
  %end = icmp eq i32 %n, 0
  br i1 %end, label %done, label %more
more:
  %m = sub i32 %n, 1
  %r = call i32 @deep(i32 %m)
  %v = load volatile i32, ptr %room
  %s = add i32 %r, %v
  ret i32 %s
done:
  ret i32 1000
}
define i32 @main() {
  %r = call i32 @deep(i32 1000)
  %p = getelementptr [4096 x i32], ptr @data, i32 0, i32 4000
  %d = load volatile i32, ptr %p
  %s = or i32 %r, %d
  ret i32 %s
}
";
    let path = out("deep.wasm");
    Build::new(target("wasm32-wasip1")).ir(ir).link(&tools(), &path).unwrap();
    assert_eq!(node(RUN_WASI, &[path.to_str().unwrap(), "deep"]).1, Some(0));
}

#[test]
fn numbers_of_128_bits() {
    let ir = "define i32 @main(i32 %argc, ptr %argv) {
  %a = sext i32 %argc to i128
  %b = add i128 %a, 18446744073709551616
  %c = mul i128 %b, %b
  %d = udiv i128 %c, %b
  %e = sub i128 %d, 18446744073709551616
  %f = trunc i128 %e to i32
  ret i32 %f
}
";
    let path = out("wide.wasm");
    Build::new(target("wasm32-wasip1")).ir(ir).link(&tools(), &path).unwrap();
    // (2^64 + 3)^2 goes round at 2^128: 6 * 2^64 + 9, and less than 2^64 + 3 goes into that 6 times, less 0
    assert_eq!(node(RUN_WASI, &[path.to_str().unwrap(), "a", "b", "c"]).1, Some(5));
    for name in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        Build::new(target(name)).ir(ir).link(&tools(), out(&format!("wide-{name}"))).unwrap();
    }
    // the one for this machine runs
    let path = out("wide");
    Build::new(Target::host().unwrap()).ir(ir).link(&tools(), &path).unwrap();
    assert_eq!(Command::new(&path).args(["b", "c"]).status().unwrap().code(), Some(5));
}

#[test]
fn a_call_that_does_not_fit_is_found_at_the_link() {
    let main = "declare i32 @add(i32)\ndefine i32 @go() {\n  %r = call i32 @add(i32 1)\n  ret i32 %r\n}\n";
    let r =
        Build::new(target("wasm32-unknown-unknown")).ir(main).ir(ADD).export("go").link(&tools(), out("misfit.wasm"));
    match r {
        Err(Error::Tool { tool: "rust-lld", stderr }) => assert!(stderr.contains("signature mismatch"), "{stderr}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn linux_programs_from_any_machine() {
    for (name, machine) in [("x86_64-unknown-linux-musl", 62), ("aarch64-unknown-linux-musl", 183)] {
        let path = out(name);
        Build::new(target(name)).ir(HELLO).link(&tools(), &path).unwrap();
        let elf = fs::read(&path).unwrap();
        assert_eq!(&elf[..4], b"\x7fELF");
        assert_eq!(elf[18], machine);
    }
}

#[test]
fn a_program_for_this_machine_runs() {
    for (k, opt) in [Opt::None, Opt::Speed, Opt::MoreSpeed, Opt::Size].into_iter().enumerate() {
        let path = out(&format!("here{k}"));
        Build::new(Target::host().unwrap()).opt(opt).ir(HELLO).link(&tools(), &path).unwrap();
        let ran = Command::new(&path).output().unwrap();
        assert_eq!(ran.stdout, b"hello from irlink\n", "{opt:?}");
        assert_eq!(ran.status.code(), Some(7), "{opt:?}");
    }
}

#[test]
fn an_object_made_before_is_linked_in() {
    let host = || Build::new(Target::host().unwrap());
    let object = out("add.o");
    host().ir(ADD).object(&tools(), &object).unwrap();
    let main =
        "declare i32 @add(i32, i32)\ndefine i32 @main() {\n  %r = call i32 @add(i32 20, i32 22)\n  ret i32 %r\n}\n";
    let path = out("two");
    host().ir(main).object_file(&object).link(&tools(), &path).unwrap();
    assert_eq!(Command::new(&path).status().unwrap().code(), Some(42));
}

#[test]
fn no_system_at_all() {
    let path = out("bare.elf");
    Build::new(target("aarch64-unknown-none"))
        .ir(ADD)
        .export("add")
        .link_arg("--entry=add")
        .link(&tools(), &path)
        .unwrap();
    assert_eq!(&fs::read(&path).unwrap()[..4], b"\x7fELF");
}

#[test]
fn mistakes_name_the_tool_that_found_them() {
    let build = |ir: &str| Build::new(Target::host().unwrap()).ir(ir).link(&tools(), out("wrong"));
    match build("define i32 @main() {\n  ret i64 0\n}\n") {
        Err(Error::Tool { tool: "opt", stderr }) => assert!(stderr.contains("2:"), "no line: {stderr}"),
        other => panic!("{other:?}"),
    }
    match build("declare i32 @nowhere()\ndefine i32 @main() {\n  %r = call i32 @nowhere()\n  ret i32 %r\n}\n") {
        Err(Error::Tool { tool: "rust-lld", stderr }) => assert!(stderr.contains("nowhere"), "{stderr}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_large_wrong_module_does_not_hang() {
    let ir = format!("nonsense\n{}", "; a comment that fills the pipe\n".repeat(100_000));
    let r = Build::new(Target::host().unwrap()).ir(ir).link(&tools(), out("large"));
    assert!(matches!(r, Err(Error::Tool { tool: "opt", .. })), "{r:?}");
}

#[test]
fn a_sysroot_without_the_tools_says_so() {
    assert!(matches!(Toolchain::at(env!("CARGO_MANIFEST_DIR")), Err(Error::NoRust(_))));
}
