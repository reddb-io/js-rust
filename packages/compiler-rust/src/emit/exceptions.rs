//! Completion records keep protected return values and exceptions pending.
use super::*;
use std::fmt::Write;

pub(super) fn definitions(module: &Emission<'_>, output: &mut String) {
    output.push_str("fn native_exception_value_string(value: &NativeValue) -> runtime::JsString { match value.clone() {\n");
    if !module.classes.is_empty() {
        output.push_str("NativeValue::Instance(object) if object.with(|o| o.error.is_some()) => error_string(object),\n");
    }
    output.push_str("value @ (NativeValue::Undefined | NativeValue::Null | NativeValue::BigInt(_) | NativeValue::Number(_) | NativeValue::Boolean(_) | NativeValue::String(_)) => native_value_string(value), _ => runtime::JsString::from(\"[object Object]\"), } }\n");
    output.push_str("fn native_exception_string(caught: &runtime::Caught) -> runtime::JsString { if runtime::caught_is::<NativeValue>(caught) { let value = runtime::caught_narrow::<NativeValue>(caught); return native_exception_value_string(&value); } runtime::caught_to_string(caught) }\n");
    if module.classes.iter().any(|c| c.name == "%Error") {
        output.push_str(include_str!("system_errors_support.rs"));
        output.push_str("fn native_caught(caught: runtime::Caught) -> NativeValue { if runtime::caught_is::<NativeValue>(&caught) { return runtime::caught_narrow::<NativeValue>(&caught); } if runtime::caught_is::<f64>(&caught) { return NativeValue::Number(runtime::caught_narrow::<f64>(&caught)); } if runtime::caught_is::<bool>(&caught) { return NativeValue::Boolean(runtime::caught_narrow::<bool>(&caught)); } if runtime::caught_is::<runtime::JsString>(&caught) { return NativeValue::String(runtime::caught_narrow::<runtime::JsString>(&caught)); } if runtime::caught_is_error(&caught) { let error = runtime::caught_error_value(&caught); let name = runtime::error_name(&error); let message = runtime::error_message(&error); let code = runtime::error_code(&error); let object = match name.well_formed_utf8().unwrap_or(\"\") {\n");
        for (index, class) in module.classes.iter().enumerate().filter(|(_, c)| c.runtime) {
            writeln!(
                output,
                "{:?} => instance_allocate_{index}(NativeClass({index})),",
                class.js_name
            )
            .unwrap();
        }
        let root = module
            .classes
            .iter()
            .position(|c| c.name == "%Error")
            .unwrap();
        writeln!(output, "_ => instance_allocate_{root}(NativeClass({root})), }}; object.with_mut(|object| {{ let error = object.error.as_mut().expect(\"validated Error receiver\"); error.name = NativeValue::String(name); if let Some(code) = code {{ error.own.extend(native_system_error_fields(&code, &message)); }} error.message = NativeValue::String(message); }}); return NativeValue::Instance(object); }} runtime::throw_type_error(\"js-rust: unknown native exception payload\".into()) }}").unwrap();
    } else {
        output.push_str("fn native_caught(caught: runtime::Caught) -> NativeValue { if runtime::caught_is::<NativeValue>(&caught) { return runtime::caught_narrow::<NativeValue>(&caught); } runtime::throw_type_error(\"js-rust: native exception conversion requires Error classes\".into()) }\n");
    }
}
pub(super) fn region(
    body: &[Stmt],
    function: &Function,
    module: &Emission<'_>,
    output: &mut String,
    flow: &FlowContext,
) {
    let mut inner = flow.clone();
    inner.region += 1;
    writeln!(
        output,
        "match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {{"
    )
    .unwrap();
    for stmt in body {
        statement_with_flow(stmt, function, module, output, &inner);
    }
    writeln!(output, "runtime::Completion::<{}>::Normal\n}})) {{ Ok(completion) => completion, Err(payload) => runtime::Completion::Throw(runtime::caught_from_panic(payload)), }}", rust_type(function.return_type.clone(), module)).unwrap();
}

/// The loops that the code written since `start` leaves or continues, as
/// `(break, continue)`. A `break` that never happens must not get an arm: it
/// would give an endless loop a value.
pub(super) fn taken_jumps<'a>(
    output: &str,
    start: usize,
    targets: &'a [JumpTarget],
) -> Vec<(usize, &'a JumpTarget, (bool, bool))> {
    let code = &output[start..];
    let taken =
        |kind: &str, id: usize| code.contains(&format!("return runtime::Completion::{kind}({id})"));
    targets
        .iter()
        .enumerate()
        .map(|(id, target)| {
            (
                id,
                target,
                (
                    taken("Break", id),
                    target.allows_continue && taken("Continue", id),
                ),
            )
        })
        .collect()
}

pub(super) fn statement(
    stmt: &Stmt,
    function: &Function,
    module: &Emission<'_>,
    output: &mut String,
    flow: &FlowContext,
) {
    statement_with_return(stmt, function, module, output, flow, None);
}

pub(super) fn generator_statement(
    stmt: &Stmt,
    function: &Function,
    module: &Emission<'_>,
    output: &mut String,
) {
    let returned = if matches!(function.return_type, Type::Void | Type::Undefined) {
        "return runtime::GeneratorStep::Returned(None)"
    } else {
        "return runtime::GeneratorStep::Returned(Some(value))"
    };
    statement_with_return(
        stmt,
        function,
        module,
        output,
        &FlowContext::default(),
        Some(returned),
    );
}

fn statement_with_return(
    stmt: &Stmt,
    function: &Function,
    module: &Emission<'_>,
    output: &mut String,
    flow: &FlowContext,
    returned_override: Option<&str>,
) {
    let Stmt::TryCatch {
        try_body,
        catch_body,
        catch_local_id,
        finally_body,
        ..
    } = stmt
    else {
        unreachable!()
    };
    let start = output.len();
    output.push_str("{ let pending = ");
    region(try_body, function, module, output, flow);
    output.push_str(";\n");
    if let Some(body) = catch_body {
        output.push_str("let pending = match pending { runtime::Completion::Throw(caught) => { ");
        if let Some(id) = catch_local_id {
            let boxed = function
                .locals
                .iter()
                .any(|local| local.id == *id && local.boxed);
            let value = if boxed {
                "native_cell(native_caught(caught))"
            } else {
                "native_caught(caught)"
            };
            writeln!(output, "let {id} = {value};").unwrap();
        } else {
            output.push_str("drop(caught); ");
        }
        region(body, function, module, output, flow);
        output.push_str(" }, completion => completion };\n");
    }
    if let Some(body) = finally_body {
        output.push_str("let final_completion = ");
        region(body, function, module, output, flow);
        output.push_str("; let pending = match final_completion { runtime::Completion::Normal => pending, completion => completion };\n");
    }
    let normal = if crate::ir::always_returns(std::slice::from_ref(stmt)) {
        "unreachable!(\"abrupt protected region\")"
    } else {
        "()"
    };
    let returned = if let Some(returned) = returned_override {
        returned
    } else if flow.region != 0 {
        "return runtime::Completion::Return(value)"
    } else {
        "return value"
    };
    writeln!(output, "match pending {{ runtime::Completion::Normal => {normal}, runtime::Completion::Return(value) => {{").unwrap();
    iterator_closes(output, &flow.targets, flow.region, 0);
    writeln!(
        output,
        "{returned} }}, runtime::Completion::Throw(caught) => runtime::rethrow_caught(caught),"
    )
    .unwrap();
    for (id, target, jumps) in taken_jumps(output, start, &flow.targets) {
        if jumps.0 {
            writeln!(output, "runtime::Completion::Break({id}) => {{").unwrap();
            iterator_closes(output, &flow.targets, flow.region, id);
            if target.region == flow.region {
                writeln!(output, "break 'native_loop_{id}; }},").unwrap();
            } else {
                writeln!(output, "return runtime::Completion::Break({id}); }},").unwrap();
            }
        }
        if jumps.1 {
            writeln!(output, "runtime::Completion::Continue({id}) => {{").unwrap();
            iterator_closes(output, &flow.targets, flow.region, id + 1);
            if target.region == flow.region {
                writeln!(output, "continue 'native_loop_{id}; }},").unwrap();
            } else {
                writeln!(output, "return runtime::Completion::Continue({id}); }},").unwrap();
            }
        }
    }
    let jump = if flow.region != 0 {
        "completion => return completion"
    } else {
        "_ => unreachable!(\"validated completion target\")"
    };
    writeln!(output, "{jump}, }} }}").unwrap();
}

pub(super) fn expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    Some(match value {
        Expr::CaughtToDyn { value, .. } => expr(value, function, module),
        Expr::CaughtNarrow { value, r#type, .. } => {
            values::checked_value(r#type, &expr(value, function, module), module)
        }
        Expr::CaughtTest {
            value, class_name, ..
        } => {
            let index = module
                .classes
                .iter()
                .position(|c| c.name == *class_name)
                .unwrap();
            format!(
                "match {} {{ NativeValue::Instance(object) => instance_is_{index}(object), _ => false }}",
                expr(value, function, module)
            )
        }
        _ => return None,
    })
}
