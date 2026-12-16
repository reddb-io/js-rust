//! Profiles describe source, independent of the input values used at runtime.
use super::{binary, compiler, oracle, success};
use std::{fs, process::Command};

#[test]
fn profiled_functions_match_node_and_refuse_unseen_sources() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("entry.cjs");
    let profile = temp.path().join("profile.json");
    let target = binary(temp.path(), "profiled");
    fs::write(
        &input,
        r#"
function make(name, body) {
    return new Function(name, body);
}
function add(a, b) {
    const fn = Function('x', 'y', 'return x + y;');
    return fn(a, b);
}
const first = make('ctx', 'return function (n) { return ctx.base + n; };');
const second = make('ctx', 'return function (n) { return ctx.base + n; };');
console.log(first !== second);
console.log(first({base: 40})(2), second({base: 1})(7));
console.log(add(11, 23), add('red', 'db'));
if (process.argv.length > 2) {
    try { make('other', 'return ctx.base;'); } catch (error) { console.log(error.name); }
    try { make('ctx', 'return ctx.base; '); } catch (error) { console.log(error.name); }
}
"#,
    )
    .unwrap();
    fs::write(
        &profile,
        r#"[["ctx","return function (n) { return ctx.base + n; };"],["ctx","return ctx.base;"],["x","y","return x + y;"]]"#,
    )
    .unwrap();
    let build = Command::new(compiler())
        .arg("build")
        .arg(&input)
        .args(["--no-engine", "--compact", "--function-profile"])
        .arg(&profile)
        .arg("--out")
        .arg(&target)
        .output()
        .unwrap();
    success(&build);
    fs::remove_file(&profile).unwrap();
    let expected = Command::new(oracle()).arg(&input).output().unwrap();
    success(&expected);
    let actual = Command::new(&target).env("PATH", "").output().unwrap();
    success(&actual);
    assert_eq!(expected.stdout, actual.stdout);
    assert_eq!(expected.stderr, actual.stderr);
    let missed = Command::new(&target)
        .arg("miss")
        .env("PATH", "")
        .output()
        .unwrap();
    success(&missed);
    assert_eq!(
        missed.stdout,
        [expected.stdout.as_slice(), b"TypeError\nTypeError\n"].concat()
    );
    assert!(missed.stderr.is_empty());
}

#[test]
fn malformed_function_profiles_preserve_existing_output() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("entry.cjs");
    let profile = temp.path().join("profile.json");
    let target = temp.path().join("out.rs");
    fs::write(&input, "console.log(new Function('x', 'return x;')(7));").unwrap();
    fs::write(&target, "previous").unwrap();
    for sample in [
        "[]",
        r#"[["x,y","return x;"]]"#,
        r#"[["x","} ); process.exit(1); (function(){"]]"#,
        r#"[["x","return __jsrust_arg_0;"]]"#,
    ] {
        fs::write(&profile, sample).unwrap();
        let build = Command::new(compiler())
            .arg("build")
            .arg(&input)
            .args(["--emit", "rust", "--function-profile"])
            .arg(&profile)
            .arg("--out")
            .arg(&target)
            .output()
            .unwrap();
        assert!(!build.status.success());
        assert!(String::from_utf8_lossy(&build.stderr).contains("JSRN0001"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "previous");
    }
}

#[test]
fn forwarded_method_argument_keeps_its_runtime_class() {
    super::compact::check_js(
        r#"
class Left { get value() { return 11; } }
class Right { get value() { return 22; } }
class Box { constructor(item) { this.item = item; } }
class Factory { wrap(item) { return new Box(item); } }
function indirectly(factory, item) {
    return factory['wrap'](item);
}
const f = new Factory();
console.log(f.wrap(new Left()).item.value);
console.log(indirectly(f, new Right()).item.value);
"#,
    );
}
