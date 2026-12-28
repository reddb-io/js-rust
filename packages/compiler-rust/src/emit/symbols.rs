use super::*;
use crate::ir;
pub(super) fn expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    let Expr::LibCall {
        r#fn, args, r#type, ..
    } = value
    else {
        return None;
    };
    let arg = || expr(&args[0], function, module);
    Some(match r#fn.as_str() {
        operation if ir::well_known_symbol(operation).is_some() => format!(
            "runtime::symbol_well_known(runtime::WellKnownSymbol::{})",
            ir::well_known_symbol(operation).unwrap()
        ),
        "sym.newAnon" => "runtime::symbol_new_anonymous()".into(),
        "sym.new" | "sym.for" => format!(
            "runtime::{}(&runtime::JsString::from({}))",
            if r#fn == "sym.new" {
                "symbol_new"
            } else {
                "symbol_for"
            },
            arg()
        ),
        "sym.toString" => format!("runtime::symbol_to_string(&({}))", arg()),
        "sym.desc" | "sym.keyFor" => {
            let Type::Union { union_id } = r#type else {
                unreachable!("validated optional string");
            };
            let arms = &module.unions[*union_id].arms;
            let string = arms.iter().position(|t| *t == Type::String).unwrap();
            let undefined = arms.iter().position(|t| *t == Type::Undefined).unwrap();
            format!(
                "match runtime::{}(&({})) {{ Some(value) => U{union_id}::V{string}(value), None => U{union_id}::V{undefined}(()), }}",
                if r#fn == "sym.desc" {
                    "symbol_description"
                } else {
                    "symbol_key_for"
                },
                arg()
            )
        }
        "dyn.typeof" => format!(
            "{{ let value = {}; runtime::JsString::from(if native_value_test(&value, \"undefined\") {{ \"undefined\" }} else if native_value_test(&value, \"boolean\") {{ \"boolean\" }} else if native_value_test(&value, \"number\") {{ \"number\" }} else if native_value_test(&value, \"string\") {{ \"string\" }} else if native_value_test(&value, \"bigint\") {{ \"bigint\" }} else if native_value_test(&value, \"symbol\") {{ \"symbol\" }} else if native_value_test(&value, \"function\") {{ \"function\" }} else {{ \"object\" }}) }}",
            arg()
        ),
        "dyn.objectValue" => format!(
            "{{ let value = {}; match value {{ NativeValue::Undefined | NativeValue::Null => NativeValue::Object(runtime::Gc::new(NativeMap {{ null_prototype: false, symbol_properties: None, entries: Vec::new(), hash_index: NativeHashIndex::default() }})), other => other }} }}",
            arg()
        ),
        "dyn.sloppyReceiver" => format!(
            "{{ let value = {}; match value {{ NativeValue::Number(_) | NativeValue::String(_) | NativeValue::Boolean(_) | NativeValue::BigInt(_) | NativeValue::Symbol(_) => runtime::throw_error_code(\"js-rust: boxing a primitive receiver for a sloppy-mode function is not ported\".into(), \"JSR1031\"), other => other }} }}",
            arg()
        ),
        // Typed as NativeValue so a checked view can wrap the refusal.
        "dyn.unportedValue" => format!(
            "{{ let unported: NativeValue = runtime::throw_error_code(format!(\"js-rust: {{}} used as a function value is not ported\", native_value_string({})), \"JSR1031\"); #[allow(unreachable_code)] unported }}",
            arg()
        ),
        "dyn.objectAssignArgs" => format!("native_object_assign_args({})", arg()),
        "dyn.arrayApply" => format!("native_array_apply_construct({})", arg()),
        "dyn.unportedConstruct" => format!(
            "{{ let unported: NativeValue = runtime::throw_error_code(format!(\"js-rust: {{}} is not ported\", native_value_string({})), \"JSR1031\"); #[allow(unreachable_code)] unported }}",
            arg()
        ),
        "http2.constants" => "native_http2_constants()".into(),
        "dyn.arrayPrototype" => "native_array_prototype_value()".into(),
        "dyn.numberPrototype" => "native_primitive_prototype(false)".into(),
        "dyn.stringPrototype" => "native_primitive_prototype(true)".into(),
        "dyn.objectPrototype" => "native_object_prototype_value()".into(),
        "dyn.errorPrototype" => "native_error_prototype_value()".into(),
        "dyn.expectUndefined" => format!(
            "{{ match {} {{ NativeValue::Undefined => (), _ => runtime::throw_type_error(\"js-rust: native value does not match the required type\".into()) }} }}",
            arg()
        ),
        "dyn.structuredClone" => format!("native_structured_clone({}, &mut Vec::new())", arg()),
        "dyn.getPrototypeOf" => format!("native_value_get_prototype({})", arg()),
        "dyn.asyncIterator" => format!("native_value_async_iterator({})", arg()),
        "dyn.forAwaitIterator" => format!("native_value_for_await_iterator({})", arg()),
        "dyn.forAwaitSync" => format!("native_value_for_await_sync(&({}))", arg()),
        "dyn.forAwaitNext" | "dyn.forAwaitClose" => format!(
            "native_async_iterator_{}(&({}), {})",
            if r#fn == "dyn.forAwaitNext" {
                "next"
            } else {
                "close"
            },
            arg(),
            expr(&args[1], function, module)
        ),
        _ => return None,
    })
}
