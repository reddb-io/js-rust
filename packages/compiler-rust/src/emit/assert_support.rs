// Legacy `assert.equal(actual, expected[, message])` / `notEqual`: loose
// equality where NaN equals NaN, and Node's generated "A == B" / "A != B"
// message for primitive operands.
fn native_assert_operand(value: &NativeValue) -> String {
    match value {
        NativeValue::String(text) => runtime::assert_inspect_string(&text.to_utf8_lossy()),
        NativeValue::Number(value) if *value == 0.0 && value.is_sign_negative() => "-0".into(),
        NativeValue::Undefined
        | NativeValue::Null
        | NativeValue::Number(_)
        | NativeValue::Boolean(_)
        | NativeValue::BigInt(_)
        | NativeValue::Symbol(_) => native_value_inspect(value.clone()),
        _ => runtime::throw_error_code(
            "js-rust: assert.equal failure messages for object operands are not ported".into(),
            "JSR1031",
        ),
    }
}

/// A message argument as its text, or `None` for Node's generated message.
/// An Error passed as the message is thrown itself.
fn native_assert_message(message: NativeValue) -> Option<String> {
    match message {
        NativeValue::Undefined | NativeValue::Null => None,
        NativeValue::String(text) => Some(text.to_utf8_lossy().to_string()),
        NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::BigInt(_) => {
            Some(native_value_string(message).to_utf8_lossy().to_string())
        }
        message if native_value_is_error(&message) => runtime::throw_value(message),
        _ => runtime::throw_error_code(
            "js-rust: an assertion with this kind of message is not ported".into(),
            "JSR1031",
        ),
    }
}

/// The strict comparisons: `Object.is`, or structural equality when `deep`.
fn native_assert_strict(
    actual: NativeValue,
    expected: NativeValue,
    message: NativeValue,
    negated: bool,
    deep: bool,
) {
    let equal = match (&actual, &expected) {
        (NativeValue::Number(left), NativeValue::Number(right)) => {
            runtime::assert_same_value_f64(*left, *right)
        }
        _ if deep => native_deep_strict_equal(actual.clone(), expected.clone()),
        _ => native_value_eq(&actual, &expected),
    };
    if equal != negated {
        return;
    }
    let message = native_assert_message(message);
    if let (true, Some(text)) = (negated, &message) {
        runtime::assert_fail(text.clone());
    }
    let is_string = |value: &NativeValue| matches!(value, NativeValue::String(_));
    let both_zero = matches!((&actual, &expected),
        (NativeValue::Number(left), NativeValue::Number(right)) if *left == 0.0 && *right == 0.0);
    runtime::assert_dyn_message(
        equal,
        &native_assert_operand(&actual),
        &native_assert_operand(&expected),
        false,
        false,
        false,
        false,
        is_string(&actual),
        is_string(&expected),
        both_zero,
        negated,
        deep,
        &runtime::string(message.as_deref().unwrap_or("")),
        message.is_some(),
    );
}

fn native_assert_strict_equal(actual: NativeValue, expected: NativeValue, message: NativeValue) {
    native_assert_strict(actual, expected, message, false, false);
}

fn native_assert_not_strict_equal(
    actual: NativeValue,
    expected: NativeValue,
    message: NativeValue,
) {
    native_assert_strict(actual, expected, message, true, false);
}

fn native_assert_deep_equal(actual: NativeValue, expected: NativeValue, message: NativeValue) {
    native_assert_strict(actual, expected, message, false, true);
}

fn native_assert_not_deep_equal(actual: NativeValue, expected: NativeValue, message: NativeValue) {
    native_assert_strict(actual, expected, message, true, true);
}

fn native_assert_fail(message: NativeValue) {
    runtime::assert_fail(native_assert_message(message).unwrap_or_else(|| "Failed".into()));
}

fn native_assert_if_error(value: NativeValue) {
    if matches!(value, NativeValue::Undefined | NativeValue::Null) {
        return;
    }
    if !native_value_is_error(&value) {
        runtime::assert_if_error_detail(&native_assert_operand(&value));
    }
    let text = |value: NativeValue, key| {
        native_value_string(native_value_get_static(value, key)).to_utf8_lossy().to_string()
    };
    let message = text(value.clone(), "message");
    if message.is_empty() {
        let constructor = native_value_get_static(value, "constructor");
        runtime::assert_if_error_detail(&text(constructor, "name"));
    }
    runtime::assert_if_error_detail(&message);
}

fn native_assert_loose(actual: NativeValue, expected: NativeValue, message: NativeValue, negate: bool) {
    let both_nan = matches!((&actual, &expected), (NativeValue::Number(left), NativeValue::Number(right)) if left.is_nan() && right.is_nan());
    let equal = both_nan || native_value_abstract_eq(&actual, &expected);
    if equal != negate {
        return;
    }
    match message {
        NativeValue::Undefined => runtime::assert_fail(format!(
            "{} {} {}",
            native_assert_operand(&actual),
            if negate { "!=" } else { "==" },
            native_assert_operand(&expected)
        )),
        NativeValue::String(text) => runtime::assert_fail(text.to_utf8_lossy().to_owned()),
        NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::Null | NativeValue::BigInt(_) => {
            runtime::assert_fail(native_value_string(message).to_utf8_lossy().to_owned())
        }
        _ => runtime::throw_error_code(
            "js-rust: assert.equal with a non-primitive message is not ported".into(),
            "JSR1031",
        ),
    }
}
