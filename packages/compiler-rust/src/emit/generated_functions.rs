//! Finite-source specialization of Function(body). Discover constructor
//! candidates from data already in the checked graph. Only exact source
//! equality can select a compiled plan. Neither stage evaluates JS text.
use super::*;
use crate::ir::DynamicField;
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Constructor {
    name: String,
    // Declaration order matters. true creates an array, false an object.
    fields: Vec<(String, bool)>,
    copy: bool,
}

pub(super) type Catalog = BTreeMap<String, Constructor>;

const COPY: &str = "if(p)for(var ks=Object.keys(p),i=0;i<ks.length;++i)if(p[ks[i]]!=null&&ks[i]!==\"__proto__\")\n  this[ks[i]]=p[ks[i]]";

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$'))
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
}

fn valid_name(name: &str) -> bool {
    identifier(name)
        && !matches!(
            name,
            "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "function"
                | "if"
                | "import"
                | "in"
                | "instanceof"
                | "new"
                | "null"
                | "return"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typeof"
                | "var"
                | "void"
                | "while"
                | "with"
                | "Object"
        )
}

fn literal(source: &str) -> Option<Constructor> {
    let (name, body) = source
        .strip_prefix("return function ")?
        .split_once("(p){\n  ")?;
    if !valid_name(name) {
        return None;
    }
    let mut body = body.strip_suffix("\n}")?;
    let copy = body.ends_with(COPY);
    if copy {
        body = body.strip_suffix(COPY)?;
        if !body.is_empty() {
            body = body.strip_suffix("\n  ")?;
        }
    }
    let mut fields = Vec::new();
    if !body.is_empty() {
        for line in body.split("\n  ") {
            let (key, value) = line.strip_prefix("this.")?.split_once('=')?;
            if !identifier(key) || key == "__proto__" {
                return None;
            }
            fields.push((
                key.to_owned(),
                match value {
                    "[]" => true,
                    "{}" => false,
                    _ => return None,
                },
            ));
        }
    }
    Some(Constructor {
        name: name.to_owned(),
        fields,
        copy,
    })
}

fn text(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::StrLit { value, .. } => Some(value),
        Expr::DynFrom { value, .. } => text(value),
        _ => None,
    }
}

fn property<'a>(fields: &'a [DynamicField], name: &str) -> Option<&'a Expr> {
    fields
        .iter()
        .find(|f| text(&f.key) == Some(name))
        .map(|f| &f.value)
}

fn object(expr: &Expr) -> Option<&[DynamicField]> {
    match expr {
        Expr::DynObjLit { fields, .. } => Some(fields),
        Expr::DynFrom { value, .. } => object(value),
        _ => None,
    }
}

// A static descriptor lists fields in initialization order. The generator
// emits one assignment per mutable default and then a guarded copy loop.
// This produces candidate strings only. Mutated metadata or a different
// generator must still match the complete string at the point of use.
fn descriptor(name: &str, fields: &[DynamicField]) -> Option<String> {
    if !valid_name(name) {
        return None;
    }
    let mut source = format!("return function {name}(p){{\n  ");
    for field in fields {
        let key = text(&field.key)?;
        let spec = object(&field.value)?;
        let value = if property(spec, "keyType").is_some() {
            "{}"
        } else if property(spec, "rule").and_then(text) == Some("repeated") {
            "[]"
        } else {
            continue;
        };
        if !identifier(key) || key == "__proto__" {
            return None;
        }
        write!(source, "this.{key}={value}\n  ").unwrap();
    }
    write!(source, "{COPY}\n}}").unwrap();
    Some(source)
}

pub(super) fn collect(module: &Module) -> Catalog {
    let mut candidates = Catalog::new();
    module.visit_expressions(&mut |expr| match expr {
        Expr::DynObjLit { fields, .. } => {
            for entry in fields {
                if let Some(name) = text(&entry.key)
                    && let Some(meta) = object(&entry.value)
                    && let Some(fields) = property(meta, "fields").and_then(object)
                    && let Some(source) = descriptor(name, fields)
                    && let Some(plan) = literal(&source)
                {
                    candidates.insert(source, plan);
                }
            }
        }
        Expr::StrLit { value, .. } => {
            if let Some(plan) = literal(value) {
                candidates.insert(value.clone(), plan);
            }
        }
        _ => {}
    });
    if std::env::var("JS_RUST_TRACE_PHASES").as_deref() == Ok("1") {
        eprintln!(
            "js-rust: {} precompiled constructor bodies",
            candidates.len()
        );
    }
    candidates
}

pub(super) fn definitions(catalog: &Catalog, out: &mut String) {
    if catalog.is_empty() {
        return;
    }
    out.push_str(include_str!("generated_functions_support.rs"));
    out.push_str("fn native_precompiled(source: NativeValue) -> NativeValue {\nlet NativeValue::String(source) = source else { return NativeValue::Undefined; };\nlet Some(source) = source.well_formed_utf8() else { return NativeValue::Undefined; };\nmatch source {\n");
    for (index, source) in catalog.keys().enumerate() {
        writeln!(
            out,
            "{source:?} => native_generated_function({index}, true),"
        )
        .unwrap();
    }
    out.push_str("_ => NativeValue::Undefined,\n} }\n");
    out.push_str("fn native_generated_name(index: usize) -> &'static str { match index {\n");
    for (index, plan) in catalog.values().enumerate() {
        writeln!(out, "{index} => {:?},", plan.name).unwrap();
    }
    out.push_str("_ => unreachable!(),\n} }\n");
    out.push_str("fn native_generated_call(index: usize, receiver: NativeValue, mut args: Vec<NativeValue>) -> NativeValue {\nlet receiver = match receiver { NativeValue::Null | NativeValue::Undefined => native_global_object(), value => value };\nmatch index {\n");
    for (index, plan) in catalog.values().enumerate() {
        writeln!(out, "{index} => {{").unwrap();
        for (key, array) in &plan.fields {
            let value = if *array {
                "NativeValue::Array(runtime::array_new(Vec::new()))"
            } else {
                "NativeValue::Object(native_function_properties_new())"
            };
            writeln!(
                out,
                "native_value_set(receiver.clone(), runtime::string({key:?}), {value});"
            )
            .unwrap();
        }
        if plan.copy {
            out.push_str("if let Some(input) = args.first() { native_generated_copy(receiver, input.clone()); }\n");
        }
        out.push_str("},\n");
    }
    out.push_str("_ => unreachable!(),\n} NativeValue::Undefined }\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_plans_preserve_order_and_reject_extra_operations() {
        let source = format!(
            "return function $Row(p){{\n  this.z=[]\n  this.labels={{}}\n  this._id2=[]\n  {COPY}\n}}"
        );
        assert_eq!(
            literal(&source),
            Some(Constructor {
                name: "$Row".into(),
                fields: vec![
                    ("z".into(), true),
                    ("labels".into(), false),
                    ("_id2".into(), true)
                ],
                copy: true,
            })
        );
        for invalid in [
            source.replace("this.z", "this.__proto__"),
            source.replace("this.z", "other.z"),
            source.replace("this.z", "this.z.y"),
            source.replace("this.z", "this[z]"),
            source.replace("this.z", "this.z;run();this.x"),
            source.replace("=[]", "=[1]"),
            source.replace("={}", "=factory()"),
            source.replace("!=null", "!==null"),
            source.replace("__proto__", "prototype"),
            source.replace("Object.keys", "Object.values"),
            source.replace("++i", "i++"),
            source.replace("$Row", "class"),
            source.replace("$Row", "Object"),
            source.replace("$Row", "0Row"),
            source.replace("$Row", "a-b"),
            source.replace("(p)", "(q)"),
            format!("{source}\nrun()"),
        ] {
            assert!(literal(&invalid).is_none(), "{invalid}");
        }
        let defaults = literal("return function A(p){\n  this.x={}\n}").unwrap();
        assert!(!defaults.copy);
        assert_eq!(defaults.fields, vec![("x".into(), false)]);
    }
}
