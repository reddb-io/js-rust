//! Large, pure dynamic literals share a constructor to avoid repeating
//! fallible calls and unwind paths per field. Keep property order,
//! exact f64 bits and fresh allocations, including for repeated subtrees.
use super::{Expr, Type};
use std::collections::{HashMap, HashSet};

// Below this size, prefer the normal straight-line construction path.
const MIN_ITEMS: usize = 64;
const MAX_DEPTH: usize = 128;

#[derive(Default)]
struct Table<'a> {
    strings: Vec<&'a str>,
    indices: HashMap<&'a str, u32>,
    words: Vec<u32>,
}

impl<'a> Table<'a> {
    fn text(&mut self, text: &'a str) -> Option<()> {
        let index = match self.indices.get(text) {
            Some(&index) => index,
            None => {
                let index = u32::try_from(self.strings.len()).ok()?;
                self.indices.insert(text, index);
                self.strings.push(text);
                index
            }
        };
        self.words.push(index);
        Some(())
    }

    fn visit(&mut self, value: &'a Expr, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        match value {
            Expr::DynFrom { value, .. } => match &**value {
                Expr::UnitLit {
                    unit: "null",
                    r#type: Type::Null,
                    ..
                } => self.words.push(0),
                Expr::BoolLit { value, .. } => self.words.push(1 + u32::from(*value)),
                Expr::NumLit { value, .. } => {
                    let bits = value.to_bits();
                    self.words.extend([3, bits as u32, (bits >> 32) as u32]);
                }
                Expr::StrLit { value, .. } => {
                    self.words.push(4);
                    self.text(value)?;
                }
                _ => return None,
            },
            Expr::DynArrLit { elems, .. } => {
                self.words.extend([5, u32::try_from(elems.len()).ok()?]);
                for child in elems {
                    self.visit(child, depth + 1)?;
                }
            }
            Expr::DynObjLit { fields, .. } => {
                self.words.extend([6, u32::try_from(fields.len()).ok()?]);
                let mut keys = HashSet::with_capacity(fields.len());
                for field in fields {
                    let Expr::StrLit { value: key, .. } = &field.key else {
                        return None;
                    };
                    // Retain the original lowering for prototype syntax,
                    // computed names, duplicates and observable expressions.
                    if key == "__proto__" || !keys.insert(key) {
                        return None;
                    }
                    self.text(key)?;
                    self.visit(&field.value, depth + 1)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

pub(super) fn expression(value: &Expr) -> Option<String> {
    let count = match value {
        Expr::DynObjLit { fields, .. } => fields.len(),
        Expr::DynArrLit { elems, .. } => elems.len(),
        _ => return None,
    };
    if count < MIN_ITEMS {
        return None;
    }
    let mut table = Table::default();
    table.visit(value, 0)?;
    Some(format!(
        "native_literal_data(&{:?}, &{:?})",
        table.strings, table.words
    ))
}

// Keep this helper in generated support code so it shares the program's
// concrete NativeValue layout. Only immutable scalar data lives in the binary.
pub(super) const SUPPORT: &str = r#"
fn native_literal_data(strings: &'static [&'static str], words: &'static [u32]) -> NativeValue {
    fn read(strings: &[runtime::JsString], words: &mut std::slice::Iter<'_, u32>) -> NativeValue {
        let mut next = || *words.next().expect("compiler literal table");
        match next() {
            0 => NativeValue::Null,
            1 => NativeValue::Boolean(false),
            2 => NativeValue::Boolean(true),
            3 => {
                let lo = u64::from(next());
                NativeValue::Number(f64::from_bits(lo | (u64::from(next()) << 32)))
            }
            4 => NativeValue::String(strings[next() as usize].clone()),
            5 => {
                let len = next();
                let mut items = Vec::with_capacity(len as usize);
                for _ in 0..len { items.push(read(strings, words)); }
                NativeValue::Array(runtime::array_new(items))
            }
            6 => {
                let len = next();
                let mut entries = Vec::with_capacity(len as usize);
                for _ in 0..len {
                    let key = *words.next().expect("compiler literal key");
                    entries.push((strings[key as usize].clone(), read(strings, words)));
                }
                native_literal_object(entries)
            }
            _ => unreachable!("compiler literal tag"),
        }
    }
    let strings: Vec<_> = strings.iter().map(|s| runtime::JsString::literal(s)).collect();
    read(&strings, &mut words.iter())
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DynamicField, Loc};

    fn loc() -> Loc {
        Loc {
            file: "input.js".into(),
            start: 0,
            end: 0,
        }
    }
    fn text(s: &str) -> Expr {
        Expr::StrLit {
            value: s.into(),
            r#type: Type::String,
            loc: loc(),
        }
    }
    fn dynamic(value: Expr) -> Expr {
        Expr::DynFrom {
            value: Box::new(value),
            r#type: Type::Dyn,
            loc: loc(),
        }
    }
    fn object(keys: &[&str]) -> Expr {
        Expr::DynObjLit {
            fields: keys
                .iter()
                .map(|k| DynamicField {
                    key: text(k),
                    value: dynamic(text("value")),
                })
                .collect(),
            r#type: Type::Dyn,
            loc: loc(),
        }
    }

    #[test]
    fn literal_data_interns_text_and_preserves_f64_bits_and_order() {
        let value = Expr::DynArrLit {
            elems: vec![
                object(&["z", "a"]),
                dynamic(Expr::NumLit {
                    value: -0.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: loc(),
                }),
                dynamic(Expr::UnitLit {
                    unit: "null",
                    r#type: Type::Null,
                    loc: loc(),
                }),
                dynamic(Expr::BoolLit {
                    value: false,
                    r#type: Type::Bool,
                    loc: loc(),
                }),
                dynamic(Expr::BoolLit {
                    value: true,
                    r#type: Type::Bool,
                    loc: loc(),
                }),
            ],
            r#type: Type::Dyn,
            loc: loc(),
        };
        let mut data = Table::default();
        data.visit(&value, 0).unwrap();
        assert_eq!(data.strings, ["z", "value", "a"]);
        assert_eq!(
            data.words,
            [5, 5, 6, 2, 0, 4, 1, 2, 4, 1, 3, 0, 1 << 31, 0, 1, 2]
        );
        assert!(expression(&value).is_none());
    }

    #[test]
    fn literal_data_falls_back_for_observable_evaluation() {
        let array = |elem| Expr::DynArrLit {
            elems: vec![elem; MIN_ITEMS],
            r#type: Type::Dyn,
            loc: loc(),
        };
        assert!(
            expression(&array(object(&["abc"])))
                .unwrap()
                .starts_with("native_literal_data(")
        );
        for elem in [
            object(&["__proto__"]),
            object(&["x", "x"]),
            dynamic(Expr::VarRef {
                local_id: "mutable".into(),
                r#type: Type::String,
                loc: loc(),
            }),
        ] {
            assert!(expression(&array(elem)).is_none());
        }
    }
}
