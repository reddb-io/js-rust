use super::*;

pub(super) fn apis() -> Vec<Api> {
    // Legacy loose `assert.equal/notEqual`. Under `assert/strict` the same
    // names mean strictEqual/notStrictEqual.
    let legacy = [("equal", "assert.equal"), ("notEqual", "assert.notEqual")]
        .into_iter()
        .map(|(member, ir)| {
            Api::native(
                "assert",
                member,
                Lowering::Direct,
                vec![Builtin {
                    ir,
                    args: vec![Type::Dyn, Type::Dyn, Type::Dyn],
                    result: Type::Void,
                    implementation: Implementation::Emitter("values"),
                }],
                "Legacy loose (==, NaN-equal) assertion with an optional message and native AssertionError/ERR_ASSERTION failure; generated messages format primitive operands",
                &["tests/corpus/rust-native-assert-equal/main.cjs"],
            )
        })
        .collect::<Vec<_>>();
    let family = |module: &'static str,
                  member: &'static str,
                  (ir, helper): (&'static str, &'static str),
                  arguments: usize| {
        Api::native(
            module,
            member,
            Lowering::Direct,
            vec![Builtin {
                ir,
                args: vec![Type::Dyn; arguments],
                result: Type::Void,
                implementation: Implementation::NativeHelper(helper),
            }],
            "Object.is or structural assertion with an optional string or Error message; generated messages format primitive operands",
            &["tests/corpus/rust-native-assert-strict/main.cjs"],
        )
    };
    let equal = ("assert.strictEqual", "native_assert_strict_equal");
    let not_equal = ("assert.notStrictEqual", "native_assert_not_strict_equal");
    let deep = ("assert.deepStrictEqual", "native_assert_deep_equal");
    let not_deep = ("assert.notDeepStrictEqual", "native_assert_not_deep_equal");
    let mut strict = Vec::new();
    for module in ["assert", "assert/strict"] {
        strict.push(family(module, "strictEqual", equal, 3));
        strict.push(family(module, "notStrictEqual", not_equal, 3));
        strict.push(family(module, "deepStrictEqual", deep, 3));
        strict.push(family(module, "notDeepStrictEqual", not_deep, 3));
        strict.push(family(
            module,
            "fail",
            ("assert.fail", "native_assert_fail"),
            1,
        ));
        strict.push(family(
            module,
            "ifError",
            ("assert.ifError", "native_assert_if_error"),
            1,
        ));
    }
    strict.push(family("assert/strict", "equal", equal, 3));
    strict.push(family("assert/strict", "notEqual", not_equal, 3));
    strict.push(family("assert/strict", "deepEqual", deep, 3));
    strict.push(family("assert/strict", "notDeepEqual", not_deep, 3));
    ["assert", "assert/strict"]
        .into_iter()
        .map(|module| {
            Api::native(
                module,
                "ok",
                Lowering::Direct,
                vec![Builtin {
                    ir: "assert.ok",
                    args: vec![Type::Dyn, Type::String],
                    result: Type::Void,
                    implementation: Implementation::Emitter("values"),
                }],
                "Truthy assertion with an optional eagerly evaluated string message and native AssertionError/ERR_ASSERTION failure",
                &["tests/corpus/5355-node-assert/main.cjs"],
            )
        })
        .chain(legacy)
        .chain(strict)
        .collect()
}
