//! Invariant field views preserve identity and all properties in the backing store.
use super::*;

/// `JS_RUST_TRACE_VIEWS=1` reports each incompatible record view pair.
fn trace_views() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("JS_RUST_TRACE_VIEWS").is_ok_and(|value| value == "1"))
}

fn same_field_name(left: &str, right: &str) -> bool {
    left == right
        || ["@iterator@", "@asyncIterator@", "@toStringTag@"]
            .into_iter()
            .any(|marker| left.contains(marker) && right.contains(marker))
}

// Rank only already compatible views. A field with different declaration
// IDs can preserve its checked representation even when the IDs differ.
// Prefer that over erasing the same field into a dynamic catch-all arm.
fn field_match_score(source: &Record, target: &Record, checked: bool) -> (usize, usize) {
    let mut exact = 0;
    let mut retained = 0;
    for field in &target.fields {
        if let Some(old) = source
            .fields
            .iter()
            .find(|old| same_field_name(&old.name, &field.name))
        {
            exact += usize::from(old.r#type == field.r#type);
            retained +=
                usize::from(checked && old.r#type != Type::Dyn && field.r#type != Type::Dyn);
        }
    }
    (exact, retained)
}

fn reaches_record(ty: &Type, target: usize, records: &[Record], unions: &[Union]) -> bool {
    fn visit(
        ty: &Type,
        target: usize,
        records: &[Record],
        unions: &[Union],
        seen: &mut std::collections::HashSet<Type>,
    ) -> bool {
        if !seen.insert(ty.clone()) {
            return false;
        }
        match ty {
            Type::Record { shape_id } => {
                *shape_id == target
                    || records.get(*shape_id).is_some_and(|record| {
                        record
                            .fields
                            .iter()
                            .any(|field| visit(&field.r#type, target, records, unions, seen))
                    })
            }
            Type::Union { union_id } => unions.get(*union_id).is_some_and(|union| {
                union
                    .arms
                    .iter()
                    .any(|arm| visit(arm, target, records, unions, seen))
            }),
            Type::Array { elem } | Type::Set { elem } | Type::Promise { inner: elem } => {
                visit(elem, target, records, unions, seen)
            }
            Type::Map { key, value } => {
                visit(key, target, records, unions, seen)
                    || visit(value, target, records, unions, seen)
            }
            Type::Func { params, ret, .. } => {
                params
                    .iter()
                    .any(|param| visit(param, target, records, unions, seen))
                    || visit(ret, target, records, unions, seen)
            }
            _ => false,
        }
    }
    visit(
        ty,
        target,
        records,
        unions,
        &mut std::collections::HashSet::new(),
    )
}

/// Reuse complete graph queries across the records considered for one
/// emission. Cache only context-independent facts, never a recursion
/// back-edge or an intermediate compatibility decision.
pub(crate) struct ViewChecks<'a> {
    records: &'a [Record],
    unions: &'a [Union],
    sets: HashMap<Type, bool>,
    reaches: HashMap<(Type, usize), bool>,
    fields: HashMap<(Type, Type, bool, bool), bool>,
    shared: bool,
}

impl<'a> ViewChecks<'a> {
    pub(crate) fn new(records: &'a [Record], unions: &'a [Union]) -> Self {
        Self {
            records,
            unions,
            sets: HashMap::new(),
            reaches: HashMap::new(),
            fields: HashMap::new(),
            shared: true,
        }
    }

    fn once(records: &'a [Record], unions: &'a [Union]) -> Self {
        Self {
            shared: false,
            ..Self::new(records, unions)
        }
    }

    fn reaches(&mut self, ty: &Type, target: usize) -> bool {
        if !self.shared {
            return reaches_record(ty, target, self.records, self.unions);
        }
        if self.reaches.len() >= 65536 {
            self.reaches.clear();
        }
        *self
            .reaches
            .entry((ty.clone(), target))
            .or_insert_with(|| reaches_record(ty, target, self.records, self.unions))
    }

    fn has_set(&mut self, ty: &Type) -> bool {
        if let Some(result) = self.sets.get(ty) {
            return *result;
        }
        let result = contains_set(ty, self.records, self.unions);
        self.sets.insert(ty.clone(), result);
        result
    }

    pub(crate) fn pairs(
        &mut self,
        source: &Type,
        target: &Type,
        dynamic: bool,
    ) -> Option<Vec<(usize, usize)>> {
        let mut attempt =
            |width, optional| view_pairs_with_mode(source, target, self, width, optional);
        attempt(false, false)
            .or_else(|| attempt(true, false))
            .or_else(|| if dynamic { attempt(true, true) } else { None })
    }
}

pub fn view_pairs(
    source: &Type,
    target: &Type,
    records: &[Record],
    unions: &[Union],
) -> Option<Vec<(usize, usize)>> {
    ViewChecks::once(records, unions).pairs(source, target, false)
}

/// A dynamically checked view shares the same property store. Typed reads
/// still validate values after writes through either view.
pub fn dynamic_view_pairs(
    source: &Type,
    target: &Type,
    records: &[Record],
    unions: &[Union],
) -> Option<Vec<(usize, usize)>> {
    ViewChecks::once(records, unions).pairs(source, target, true)
}

fn view_pairs_with_mode(
    source: &Type,
    target: &Type,
    checks: &mut ViewChecks<'_>,
    allow_callback_width: bool,
    allow_optional_widening: bool,
) -> Option<Vec<(usize, usize)>> {
    let records = checks.records;
    let unions = checks.unions;
    // The source and destination are immutable during a comparison.
    // Borrow their arms even in the single-type case. Emission can compare
    // thousands of concrete shapes against the same union.
    fn arms<'a>(ty: &'a Type, unions: &'a [Union]) -> Option<&'a [Type]> {
        match ty {
            Type::Union { union_id } => unions.get(*union_id).map(|u| u.arms.as_slice()),
            _ => Some(std::slice::from_ref(ty)),
        }
    }
    fn optional(ty: &Type, unions: &[Union]) -> bool {
        matches!(ty, Type::Dyn | Type::Undefined)
            || matches!(ty, Type::Union { union_id } if unions.get(*union_id).is_some_and(|u| u.arms.contains(&Type::Undefined)))
    }
    fn field_view_compatible_inner(
        source: &Type,
        target: &Type,
        records: &[Record],
        unions: &[Union],
        depth: usize,
        allow_callback_width: bool,
        allow_optional_widening: bool,
        active: &mut Vec<(Type, Type)>,
        checks: &mut ViewChecks<'_>,
    ) -> bool {
        if source == target {
            return true;
        }
        // Web platform records such as Response and Blob contain methods
        // whose Promise payloads point back to another projection of the
        // same record graph. Treat a pair already being compared as the
        // coinductive back-edge of one shared checked view; the surrounding
        // fields still have to prove compatibility before that pair is seen.
        if active
            .iter()
            .any(|(left, right)| left == source && right == target)
        {
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
            {
                let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                else {
                    return false;
                };
                let source_fields = &source_record.fields;
                let target_fields = &target_record.fields;
                // A recursive mutable slot can later receive a value through
                // either view. Width conversion at this back-edge would let a
                // narrow write drop fields required by the wider view.
                if source_fields.len() != target_fields.len()
                    || source_fields
                        .iter()
                        .zip(target_fields)
                        .any(|(source, target)| !same_field_name(&source.name, &target.name))
                {
                    if trace_views() {
                        eprintln!("js-rust: view back-edge mismatch: r{source_id} -> r{target_id}");
                    }
                    return false;
                }
            }
            return true;
        }
        if depth >= 64 {
            if trace_views() {
                eprintln!("js-rust: view depth limit: {source:?} -> {target:?}");
            }
            return false;
        }
        active.push((source.clone(), target.clone()));
        let compatible = (|| {
            // Closed records store every property as NativeValue. An erased view
            // is therefore memory-safe even when it admits undefined; typed reads
            // through the original view retain their runtime brand checks.
            if *target == Type::Dyn {
                return true;
            }
            if super::callable_view_compatible(source, target) {
                return true;
            }
            // Promise payloads are produced once and observed covariantly. Their
            // closed-record payloads may therefore share the same structural view
            // used by a direct field, while unrelated primitive payloads remain
            // incompatible in the generic callable ABI.
            if let (
                Type::Promise {
                    inner: source_inner,
                },
                Type::Promise {
                    inner: target_inner,
                },
            ) = (source, target)
            {
                if **target_inner == Type::Void && **source_inner != Type::Void {
                    // A Promise<void> observer discards its fulfillment
                    // value. The shared promise handle still carries that
                    // value for observers of the original view.
                    return true;
                }
                return field_view_compatible_inner(
                    source_inner,
                    target_inner,
                    records,
                    unions,
                    depth + 1,
                    allow_callback_width,
                    allow_optional_widening,
                    active,
                    checks,
                );
            }
            if let Type::Union { union_id } = source
                && let Some(source_union) = unions.get(*union_id)
                && !source_union.arms.is_empty()
                && source_union.arms.iter().all(|source_arm| {
                    field_view_compatible_inner(
                        source_arm,
                        target,
                        records,
                        unions,
                        depth + 1,
                        allow_callback_width,
                        allow_optional_widening,
                        active,
                        checks,
                    )
                })
            {
                // A field can acquire several storage ABIs as control flow
                // merges assignments (for example `T[]` and the `any[]`
                // produced by Array.isArray(JSON.parse(...).items)).  The
                // property store erases those arms to one NativeValue.  A
                // checked record view may expose the merged field as T when
                // every possible source arm can itself back that view; typed
                // reads and writes retain the mapped array/record checks.
                return true;
            }
            if let (Type::Array { elem: source_elem }, Type::Array { elem: target_elem }) =
                (source, target)
            {
                // Arrays are identity-bearing mutable containers backed by the
                // checked array view ABI. A callable field may therefore expose
                // Array<Dyn> as Array<T> (or the reverse) while reads and writes
                // continue to validate both element contracts. Closed element
                // ABIs still need one recursive match so a union such as
                // `VNode[] | string[]` does not make every array arm compatible
                // with every other arm.
                return **source_elem != Type::Void
                    && **target_elem != Type::Void
                    && !checks.has_set(source_elem)
                    && !checks.has_set(target_elem)
                    && (**source_elem == Type::Dyn
                        || **target_elem == Type::Dyn
                        || field_view_compatible_inner(
                            source_elem,
                            target_elem,
                            records,
                            unions,
                            depth + 1,
                            allow_callback_width,
                            allow_optional_widening,
                            active,
                            checks,
                        ));
            }
            // A source callback may back a target callback when every argument
            // accepted by the target is also accepted by the source. Records
            // therefore flow in the opposite direction for parameters, while
            // the result flows from source to target.
            if allow_callback_width
                && let (
                    Type::Func {
                        params: source_params,
                        ret: source_ret,
                        rest: source_rest,
                    },
                    Type::Func {
                        params: target_params,
                        ret: target_ret,
                        rest: target_rest,
                    },
                ) = (source, target)
                && source_rest == target_rest
                && (source_params.len() == target_params.len()
                    || (!*source_rest && source_params.len() < target_params.len()))
                && target_params
                    .iter()
                    .zip(source_params)
                    .all(|(target, source)| {
                        field_view_compatible_inner(
                            target,
                            source,
                            records,
                            unions,
                            depth + 1,
                            allow_callback_width,
                            allow_optional_widening,
                            active,
                            checks,
                        )
                    })
                // An observer typed as returning void discards the result
                // of a fluent method. The forwarding adapter still invokes
                // the original function and keeps its receiver and effects.
                && (**target_ret == Type::Void
                    || field_view_compatible_inner(
                        source_ret,
                        target_ret,
                        records,
                        unions,
                        depth + 1,
                        allow_callback_width,
                        allow_optional_widening,
                        active,
                        checks,
                    ))
            {
                return true;
            }
            // Record views share mutable storage. Exposing a required field as
            // optional would permit a later write of `undefined` through the view
            // and violate the source shape's invariant.
            if !allow_optional_widening && optional(target, unions) && !optional(source, unions) {
                return false;
            }
            // A dynamic property store can be exposed through a checked typed
            // view without changing object identity. Reads through the narrow
            // record perform the native brand check and writes remain a subset of
            // values accepted by the dynamic source slot. Arrays use their
            // existing checked mapped view, including recursive record elements.
            if *source == Type::Dyn {
                let target_arms = match target {
                    Type::Union { union_id } => {
                        unions.get(*union_id).map(|union| union.arms.as_slice())
                    }
                    _ => None,
                };
                let target_arms = target_arms.unwrap_or(std::slice::from_ref(target));
                if !target_arms.is_empty()
                && target_arms.iter().all(|arm| {
                    matches!(
                        arm,
                        Type::F64
                            | Type::Bigint
                            | Type::String
                            | Type::Bool
                            | Type::Symbol
                            | Type::Null
                            | Type::Undefined
                    ) || matches!(arm, Type::Func { .. } if !checks.has_set(arm))
                    || matches!(arm, Type::Array { elem } if **elem != Type::Void && !checks.has_set(arm))
                    || matches!(arm, Type::Record { shape_id } if records.get(*shape_id).is_some_and(|record| {
                        !record.tuple
                            && !record.fields.iter().any(|field| field.name == "\0js-rust.call")
                            && !checks.has_set(arm)
                    }))
                })
            {
                return true;
            }
            }
            if allow_optional_widening
                && let Type::Union { union_id } = source
                && let Some(source_union) = unions.get(*union_id)
                && source_union
                    .arms
                    .iter()
                    .any(|arm| matches!(arm, Type::Null | Type::Undefined))
            {
                // A checked read may narrow T | nullish to T. For a flattened
                // union T, require the same present arms in both directions:
                // writes through the required view must still fit the source.
                let required = match target {
                    Type::Union { union_id } => unions.get(*union_id).map(|u| u.arms.as_slice()),
                    _ => Some(std::slice::from_ref(target)),
                };
                let equivalent = |a: &Type, b: &Type| {
                    super::record_equivalence::equivalent(a, b, records, unions)
                };
                if let Some(required) = required
                    && !required.is_empty()
                    && required.iter().all(|arm| {
                        !matches!(arm, Type::Null | Type::Undefined)
                            && source_union.arms.iter().any(|old| equivalent(old, arm))
                    })
                    && source_union.arms.iter().all(|old| {
                        matches!(old, Type::Null | Type::Undefined)
                            || required.iter().any(|arm| equivalent(old, arm))
                    })
                {
                    return true;
                }
            }
            if allow_optional_widening
                && matches!(source, Type::Record { .. })
                && let Type::Union { union_id } = target
                && let Some(target_union) = unions.get(*union_id)
            {
                // A checked structural view may expose a present record as an
                // optional record. The property store remains shared; the
                // emitter wraps the existing record handle in the target
                // union arm when that field is read. Require one unique
                // present arm so no runtime shape guess is involved.
                let present = target_union
                    .arms
                    .iter()
                    .filter(|arm| !matches!(arm, Type::Null | Type::Undefined))
                    .filter(|arm| {
                        field_view_compatible_inner(
                            source,
                            arm,
                            records,
                            unions,
                            depth + 1,
                            allow_callback_width,
                            allow_optional_widening,
                            active,
                            checks,
                        )
                    })
                    .count();
                if present == 1
                    && target_union.arms.iter().all(|arm| {
                        matches!(
                            arm,
                            Type::Null
                                | Type::Undefined
                                | Type::String
                                | Type::F64
                                | Type::Bool
                                | Type::Bigint
                                | Type::Array { .. }
                                | Type::Record { .. }
                        )
                    })
                {
                    return true;
                }
            }
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
                && let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                && allow_optional_widening
                && !source_record.tuple
                && !target_record.tuple
                && source_record.index_value.is_none()
                && let Some(target_index) = target_record.index_value.as_ref()
                && source_record.fields.len() == target_record.fields.len()
                && source_record.fields.iter().all(|field| {
                    target_record
                        .fields
                        .iter()
                        .find(|other| same_field_name(&other.name, &field.name))
                        .is_some_and(|other| {
                            field_view_compatible_inner(
                                &field.r#type,
                                &other.r#type,
                                records,
                                unions,
                                depth + 1,
                                allow_callback_width,
                                allow_optional_widening,
                                active,
                                checks,
                            )
                        })
                        && field_view_compatible_inner(
                            &field.r#type,
                            target_index,
                            records,
                            unions,
                            depth + 1,
                            allow_callback_width,
                            allow_optional_widening,
                            active,
                            checks,
                        )
                })
            {
                // A checked JSON index view can add unknown keys to a closed
                // record. The named slots keep their own checked field views.
                return true;
            }
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
                && let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                && !source_record.tuple
                && !target_record.tuple
                && let (Some(source_index), Some(target_index)) = (
                    source_record.index_value.as_ref(),
                    target_record.index_value.as_ref(),
                )
                && !source_record.fields.is_empty()
                && source_record.fields.len() == target_record.fields.len()
                && source_record.fields.iter().all(|field| {
                    target_record
                        .fields
                        .iter()
                        .find(|other| same_field_name(&other.name, &field.name))
                        .is_some_and(|other| {
                            field_view_compatible_inner(
                                &field.r#type,
                                &other.r#type,
                                records,
                                unions,
                                depth + 1,
                                allow_callback_width,
                                allow_optional_widening,
                                active,
                                checks,
                            )
                        })
                })
                && field_view_compatible_inner(
                    source_index,
                    target_index,
                    records,
                    unions,
                    depth + 1,
                    allow_callback_width,
                    allow_optional_widening,
                    active,
                    checks,
                )
                && field_view_compatible_inner(
                    target_index,
                    source_index,
                    records,
                    unions,
                    depth + 1,
                    allow_callback_width,
                    allow_optional_widening,
                    active,
                    checks,
                )
            {
                // Interfaces that extend a JSON dictionary retain both
                // named fields and an index contract. Their nested views can
                // share storage when both directions validate the index and
                // every named field has a checked view.
                return true;
            }
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
                && let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                && allow_optional_widening
                && !source_record.tuple
                && !target_record.tuple
                && source_record.fields.is_empty()
                && target_record.fields.is_empty()
                && let (Some(source_index), Some(target_index)) = (
                    source_record.index_value.as_ref(),
                    target_record.index_value.as_ref(),
                )
                && !checks.has_set(source)
                && !checks.has_set(target)
            {
                // Two recursive dictionaries may have distinct checker shape
                // ids while sharing the same NativeValue property store.
                // Compare their value views coinductively and check typed
                // reads through either alias after writes.
                return field_view_compatible_inner(
                    source_index,
                    target_index,
                    records,
                    unions,
                    depth + 1,
                    allow_callback_width,
                    allow_optional_widening,
                    active,
                    checks,
                );
            }
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
                && let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                && allow_optional_widening
                && !source_record.tuple
                && !target_record.tuple
                && source_record.index_value.is_none()
                && target_record.fields.is_empty()
                && let Some(index) = target_record.index_value.as_ref()
            {
                // A fixed-field object can back a recursive JSON dictionary
                // through the shared property store. Every present field
                // must have a checked view into the dictionary's value union.
                return source_record.fields.iter().all(|field| {
                    field_view_compatible_inner(
                        &field.r#type,
                        index,
                        records,
                        unions,
                        depth + 1,
                        allow_callback_width,
                        allow_optional_widening,
                        active,
                        checks,
                    )
                });
            }
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
                && let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                && allow_optional_widening
                && !source_record.tuple
                && source_record.fields.is_empty()
                && let Some(index) = source_record.index_value.as_ref()
                && !target_record.tuple
                && target_record.index_value.is_none()
                && !checks.has_set(target)
            {
                // A Record<string, unknown> can back a fixed-field view at
                // any nesting depth. Missing optional keys stay absent; reads
                // through the typed view check the value stored at that key.
                return target_record.fields.iter().all(|field| {
                    field_view_compatible_inner(
                        index,
                        &field.r#type,
                        records,
                        unions,
                        depth + 1,
                        allow_callback_width,
                        allow_optional_widening,
                        active,
                        checks,
                    )
                });
            }
            if let (
                Type::Record {
                    shape_id: source_id,
                },
                Type::Record {
                    shape_id: target_id,
                },
            ) = (source, target)
                && let (Some(source_record), Some(target_record)) =
                    (records.get(*source_id), records.get(*target_id))
                && !source_record.tuple
                && !target_record.tuple
                && source_record.index_value.is_none()
                && target_record.index_value.is_none()
                && source_record
                    .fields
                    .iter()
                    .any(|field| field.name == "\0js-rust.call")
                    == target_record
                        .fields
                        .iter()
                        .any(|field| field.name == "\0js-rust.call")
            {
                // Reject missing required keys before walking recursive field
                // graphs. Optional fields still need the set check below.
                if missing_required(source_record, target_record, unions) {
                    return false;
                }
                let different_keys = source_record.fields.len() != target_record.fields.len()
                    || source_record.fields.iter().any(|field| {
                        !target_record
                            .fields
                            .iter()
                            .any(|other| same_field_name(&other.name, &field.name))
                    });
                if different_keys
                    && target_record.fields.iter().any(|target_field| {
                        source_record.fields.iter().any(|source_field| {
                            same_field_name(&source_field.name, &target_field.name)
                                && checks.reaches(&source_field.r#type, *source_id)
                                && checks.reaches(&target_field.r#type, *target_id)
                        })
                    })
                {
                    return false;
                }
                return target_record.fields.iter().all(|target_field| {
                    match source_record
                        .fields
                        .iter()
                        .find(|field| same_field_name(&field.name, &target_field.name))
                    {
                        Some(source_field) => field_view_compatible_inner(
                            &source_field.r#type,
                            &target_field.r#type,
                            records,
                            unions,
                            depth + 1,
                            allow_callback_width,
                            allow_optional_widening,
                            active,
                            checks,
                        ),
                        // A missing optional property is still absent in the
                        // shared backing object; writing through the new view
                        // must remain observable through the original reference.
                        None => {
                            optional(&target_field.r#type, unions)
                                && !checks.has_set(&target_field.r#type)
                        }
                    }
                });
            }
            if super::record_equivalence::equivalent(source, target, records, unions) {
                return true;
            }
            if !matches!(source, Type::Union { .. }) && !matches!(target, Type::Union { .. }) {
                return false;
            }
            let source_arms = match source {
                Type::Union { union_id } => {
                    unions.get(*union_id).map(|union| union.arms.as_slice())
                }
                _ => None,
            };
            let target_arms = match target {
                Type::Union { union_id } => {
                    unions.get(*union_id).map(|union| union.arms.as_slice())
                }
                _ => None,
            };
            let source_arms = source_arms.unwrap_or(std::slice::from_ref(source));
            let target_arms = target_arms.unwrap_or(std::slice::from_ref(target));
            !source_arms.is_empty()
                && source_arms.iter().all(|source_arm| {
                    // `USDReference | USDParameter` in raffel's USD spec: a
                    // closed `{ $ref }` arm also fits a dictionary arm, but an
                    // identical (or equivalent) target arm is the unambiguous
                    // view of it.
                    if target_arms.iter().any(|target_arm| {
                        target_arm == source_arm
                            || super::record_equivalence::equivalent(
                                source_arm, target_arm, records, unions,
                            )
                    }) {
                        return true;
                    }
                    let matches = target_arms
                        .iter()
                        .filter(|target_arm| {
                            field_view_compatible_inner(
                                source_arm,
                                target_arm,
                                records,
                                unions,
                                depth + 1,
                                allow_callback_width,
                                allow_optional_widening,
                                active,
                                checks,
                            )
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    if matches.len() > 1 {
                        // `USDPathItem` (optional `$ref` plus operations) also
                        // fits a `{ $ref }` arm by width; the arm with the same
                        // field names is its unambiguous view.
                        // Nested steps may all have {kind, feature}, and the
                        // features themselves {path, options}. Only compare
                        // names among already compatible alternatives. Stop
                        // on ties and bound recursion for cyclic graphs.
                        fn same_fields(
                            a: &Type,
                            b: &Type,
                            records: &[Record],
                            depth: usize,
                        ) -> bool {
                            let (Type::Record { shape_id: a }, Type::Record { shape_id: b }) =
                                (a, b)
                            else {
                                return false;
                            };
                            let (Some(a), Some(b)) = (records.get(*a), records.get(*b)) else {
                                return false;
                            };
                            a.tuple == b.tuple
                                && a.index_value.is_some() == b.index_value.is_some()
                                && a.fields.len() == b.fields.len()
                                && a.fields.iter().all(|field| {
                                    b.fields.iter().any(|other| {
                                        field.name == other.name
                                            && (depth == 0
                                                || !matches!(field.r#type, Type::Record { .. })
                                                || same_fields(
                                                    &field.r#type,
                                                    &other.r#type,
                                                    records,
                                                    depth - 1,
                                                ))
                                    })
                                })
                        }
                        for level in 0..=2 {
                            match matches
                                .iter()
                                .filter(|target| same_fields(source_arm, target, records, level))
                                .count()
                            {
                                0 => break,
                                1 => return true,
                                _ => {}
                            }
                        }
                        // Both variants of a nested union can have the same
                        // keys, with a different optional never slot in each.
                        // Apply the same preference as the outer checked view
                        // among compatible equal-width records. A tie must
                        // still fail, independent of declaration order.
                        if allow_optional_widening
                            && let Type::Record { shape_id } = source_arm
                            && matches
                                .iter()
                                .all(|arm| same_fields(source_arm, arm, records, 0))
                        {
                            let scores = matches.iter().map(|arm| {
                                let Type::Record { shape_id: other } = arm else {
                                    unreachable!()
                                };
                                field_match_score(&records[*shape_id], &records[*other], true)
                            });
                            if let Some(best) = scores.clone().max()
                                && scores.filter(|score| *score == best).count() == 1
                            {
                                return true;
                            }
                        }
                        if trace_views() {
                            eprintln!("js-rust: view ambiguous arm {source_arm:?} -> {matches:?}");
                        }
                    }
                    matches.len() == 1
                })
        })();
        active.pop();
        if !compatible && trace_views() {
            let describe = |ty: &Type| match ty {
                Type::Record { shape_id } => records.get(*shape_id).map_or_else(
                    || format!("{ty:?}"),
                    |record| {
                        format!(
                            "r{shape_id} tuple={} index={:?} fields={:?}",
                            record.tuple,
                            record.index_value,
                            record
                                .fields
                                .iter()
                                .map(|field| format!("{}: {:?}", field.name, field.r#type))
                                .collect::<Vec<_>>()
                        )
                    },
                ),
                Type::Union { union_id } => {
                    format!(
                        "{ty:?} arms={:?}",
                        unions.get(*union_id).map(|union| &union.arms)
                    )
                }
                _ => format!("{ty:?}"),
            };
            eprintln!(
                "js-rust: view incompatible at depth {depth} (widening={allow_optional_widening}, sets={}/{}): {} -> {}",
                checks.has_set(source),
                checks.has_set(target),
                describe(source),
                describe(target)
            );
        }
        compatible
    }
    fn missing_required(source: &Record, target: &Record, unions: &[Union]) -> bool {
        target.fields.iter().any(|field| {
            !optional(&field.r#type, unions)
                && !source
                    .fields
                    .iter()
                    .any(|old| same_field_name(&old.name, &field.name))
        })
    }
    fn field_view_compatible(
        source: &Type,
        target: &Type,
        checks: &mut ViewChecks<'_>,
        allow_callback_width: bool,
        allow_optional_widening: bool,
    ) -> bool {
        if source == target {
            return true;
        }
        // Only cache complete depth-zero comparisons. Inside a recursive
        // comparison the same pair can be a back-edge with different rules.
        let key = checks.shared.then(|| {
            (
                source.clone(),
                target.clone(),
                allow_callback_width,
                allow_optional_widening,
            )
        });
        if let Some(value) = key.as_ref().and_then(|k| checks.fields.get(k)) {
            return *value;
        }
        let result = field_view_compatible_inner(
            source,
            target,
            checks.records,
            checks.unions,
            0,
            allow_callback_width,
            allow_optional_widening,
            &mut Vec::new(),
            checks,
        );
        if let Some(key) = key {
            if checks.fields.len() >= 65536 {
                checks.fields.clear();
            }
            checks.fields.insert(key, result);
        }
        result
    }
    let targets = arms(target, unions)?;
    let sources = arms(source, unions)?;
    if !sources.iter().any(|t| matches!(t, Type::Record { .. })) {
        return None;
    }
    sources
        .iter()
        .enumerate()
        .map(|(from, ty)| {
            let Type::Record { shape_id } = ty else {
                if !matches!(ty, Type::Null | Type::Undefined) {
                    return None;
                }
                let choices = targets
                    .iter()
                    .enumerate()
                    .filter(|(_, target)| *target == ty)
                    .collect::<Vec<_>>();
                return (choices.len() == 1).then(|| (from, choices[0].0));
            };
            let source = records.get(*shape_id)?;
            if source.tuple {
                return None;
            }
            if let Some(source_index) = source.index_value.as_ref() {
                // A Record<string, unknown> intersection still has typed
                // named fields. A closed consumer of those same fields can
                // borrow the live store without reinterpreting the index or
                // losing keys that are visible through the original alias.
                if !source.fields.is_empty() {
                    if *source_index != Type::Dyn
                        || source.fields.iter().any(|f| f.name == "\0js-rust.call")
                    {
                        return None;
                    }
                    let mut choices = targets.iter().enumerate().filter_map(|(to, ty)| {
                        let Type::Record { shape_id } = ty else {
                            return None;
                        };
                        let target = records.get(*shape_id)?;
                        (!target.tuple
                            && target.index_value.is_none()
                            && !target.fields.is_empty()
                            && target.fields.iter().all(|field| {
                                source.fields.iter().any(|old| {
                                    same_field_name(&old.name, &field.name)
                                        && old.r#type == field.r#type
                                })
                            })
                            && !checks.has_set(ty))
                        .then_some(to)
                    });
                    let to = choices.next()?;
                    return choices.next().is_none().then_some((from, to));
                }
                // Pure dictionaries use the same NativeValue-backed property
                // store regardless of their checker value view. Preserve the
                // object identity when a typed dictionary is passed through
                // Record<string, unknown> or a validated fixed-field view (and
                // validate typed reads lazily).
                let choices = targets
                    .iter()
                    .enumerate()
                    .filter_map(|(to, ty)| {
                        let Type::Record { shape_id } = ty else {
                            return None;
                        };
                        let target = records.get(*shape_id)?;
                        (!target.tuple
                            && (target.fields.is_empty()
                                || allow_optional_widening
                                    && !target
                                        .fields
                                        .iter()
                                        .any(|field| field.name == "\0js-rust.call")
                                    && target.fields.iter().all(|field| {
                                        field_view_compatible(
                                            source_index,
                                            &field.r#type,
                                            checks,
                                            allow_callback_width,
                                            allow_optional_widening,
                                        )
                                    }))
                            && !checks.has_set(ty)
                            && target.index_value.as_ref().is_none_or(|target_index| {
                                field_view_compatible(
                                    source_index,
                                    target_index,
                                    checks,
                                    allow_callback_width,
                                    allow_optional_widening,
                                )
                            }))
                        .then_some(to)
                    })
                    .collect::<Vec<_>>();
                return (choices.len() == 1).then(|| (from, choices[0]));
            }
            // Preserve the exact arm whenever one exists. A source record
            // can also satisfy a narrower width view, but that must not make an
            // otherwise exact union remapping ambiguous: keeping the original
            // shape is both the most precise choice and the only choice that
            // retains every statically known field.
            let exact = targets
                .iter()
                .enumerate()
                .filter_map(|(to, ty)| {
                    (ty == &Type::Record {
                        shape_id: *shape_id,
                    })
                        .then_some(to)
                })
                .collect::<Vec<_>>();
            if exact.len() == 1 {
                return Some((from, exact[0]));
            }
            if exact.len() > 1 {
                return None;
            }
            let choices = targets
                .iter()
                .enumerate()
                .filter_map(|(to, ty)| {
                    let Type::Record { shape_id } = ty else {
                        return None;
                    };
                    let target = records.get(*shape_id)?;
                    if target.tuple || missing_required(source, target, unions) {
                        return None;
                    }
                    let index_view = target.index_value.as_ref().is_none_or(|index| {
                        *index == Type::Dyn
                            || source.fields.iter().all(|field| {
                                field_view_compatible(
                                    &field.r#type,
                                    index,
                                    checks,
                                    allow_callback_width,
                                    allow_optional_widening,
                                )
                            })
                    });
                    (index_view
                        && source
                            .fields
                            .iter()
                            .any(|field| field.name == "\0js-rust.call")
                            == target
                                .fields
                                .iter()
                                .any(|field| field.name == "\0js-rust.call")
                        && target.fields.iter().all(|f| {
                            match source
                                .fields
                                .iter()
                                .find(|old| same_field_name(&old.name, &f.name))
                            {
                                Some(old) => field_view_compatible(
                                    &old.r#type,
                                    &f.r#type,
                                    checks,
                                    allow_callback_width,
                                    allow_optional_widening,
                                ),
                                // A view exposes an absent optional key without
                                // defining it or copying the shared property store.
                                None => optional(&f.r#type, unions) && !checks.has_set(&f.r#type),
                            }
                        }))
                    .then_some(to)
                })
                .collect::<Vec<_>>();
            if choices.len() == 1 {
                return Some((from, choices[0]));
            }
            if allow_callback_width && !choices.is_empty() {
                // A broader union can contain several safe views. Retain a
                // uniquely more precise view when it preserves more of the
                // source's declared field ABIs; equal scores stay ambiguous.
                let mut scored = choices
                    .iter()
                    .map(|to| {
                        let Type::Record { shape_id } = &targets[*to] else {
                            unreachable!()
                        };
                        let target = &records[*shape_id];
                        let present = if allow_optional_widening {
                            target
                                .fields
                                .iter()
                                .filter(|field| {
                                    source
                                        .fields
                                        .iter()
                                        .any(|old| same_field_name(&old.name, &field.name))
                                })
                                .count()
                        } else {
                            0
                        };
                        let score = field_match_score(source, target, allow_optional_widening);
                        // If two candidates preserve the same source fields,
                        // prefer the one that does not invent additional
                        // absent optional keys. That is the strictest checked
                        // view and avoids ambiguity between (for example) a
                        // scalar token and a wider token carrying optional
                        // end metadata.
                        let complete = usize::from(present == target.fields.len());
                        (*to, (present, score, complete))
                    })
                    .collect::<Vec<_>>();
                scored.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
                if scored.len() == 1 || scored[0].1 > scored[1].1 {
                    return Some((from, scored[0].0));
                }
            }
            None
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(id: usize, fields: &[(&str, Type)]) -> Record {
        Record {
            id,
            fields: fields
                .iter()
                .map(|(name, ty)| Field {
                    name: (*name).into(),
                    r#type: ty.clone(),
                })
                .collect(),
            declared_order: fields.iter().map(|(name, _)| (*name).into()).collect(),
            tuple: false,
            index_value: None,
        }
    }
    #[test]
    fn nested_checked_views_prefer_exact_slots_but_reject_ties() {
        let rec = |shape_id| Type::Record { shape_id };
        let union = |union_id| Type::Union { union_id };
        let records = [
            record(0, &[("literal", rec(1)), ("value", Type::Dyn)]),
            record(
                1,
                &[(
                    "children",
                    Type::Array {
                        elem: Box::new(Type::String),
                    },
                )],
            ),
            record(2, &[("literal", rec(3)), ("value", Type::Dyn)]),
            record(
                3,
                &[(
                    "children",
                    Type::Array {
                        elem: Box::new(Type::Dyn),
                    },
                )],
            ),
            record(4, &[("literal", rec(3)), ("value", Type::Undefined)]),
            record(5, &[("default", union(0))]),
            record(6, &[("default", union(1))]),
            record(7, &[("literal", rec(3)), ("value", Type::Dyn)]),
            record(8, &[("literal", Type::Dyn), ("value", Type::Dyn)]),
        ];
        for (first, second, accepted) in [
            (2, 4, true),
            (4, 2, true),
            (2, 8, true),
            (8, 2, true),
            (2, 7, false),
        ] {
            let unions = [
                Union {
                    id: 0,
                    arms: vec![rec(0), Type::Undefined],
                },
                Union {
                    id: 1,
                    arms: vec![rec(first), rec(second), Type::Undefined],
                },
            ];
            assert_eq!(
                dynamic_view_pairs(&rec(5), &rec(6), &records, &unions).is_some(),
                accepted
            );
            assert_eq!(
                dynamic_view_pairs(&rec(0), &union(1), &records, &unions),
                accepted.then(|| vec![(0, usize::from(first != 2))])
            );
        }
    }

    #[test]
    fn checked_optional_union_view_preserves_every_present_arm() {
        let array = Type::Array {
            elem: Box::new(Type::String),
        };
        let unions = [
            Union {
                id: 0,
                arms: vec![array.clone(), Type::String, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::String, array.clone()],
            },
            Union {
                id: 2,
                arms: vec![Type::String, Type::Bool],
            },
            Union {
                id: 3,
                arms: vec![Type::String, array, Type::Bool],
            },
        ];
        let records = (0..4)
            .map(|id| record(id, &[("path", Type::Union { union_id: id })]))
            .collect::<Vec<_>>();
        let source = Type::Record { shape_id: 0 };
        let view = |shape_id| Type::Record { shape_id };
        assert!(view_pairs(&source, &view(1), &records, &unions).is_none());
        assert!(dynamic_view_pairs(&source, &view(1), &records, &unions).is_some());
        assert!(dynamic_view_pairs(&source, &view(2), &records, &unions).is_none());
        assert!(dynamic_view_pairs(&source, &view(3), &records, &unions).is_none());
    }
    #[test]
    fn nested_union_view_distinguishes_step_options_and_refuses_ties() {
        let obj = |shape_id| Type::Record { shape_id };
        let mut records = vec![
            record(0, &[("port", Type::F64), ("schema", Type::String)]),
            record(1, &[("port", Type::F64)]),
            record(2, &[("port", Type::F64), ("schema", Type::Dyn)]),
            record(3, &[("options", obj(0))]),
            record(4, &[("options", obj(1))]),
            record(5, &[("options", obj(2))]),
            record(6, &[("feature", obj(3)), ("kind", Type::String)]),
            record(7, &[("feature", obj(4)), ("kind", Type::String)]),
            record(8, &[("feature", obj(5)), ("kind", Type::String)]),
            record(9, &[("kind", Type::String)]),
            record(10, &[("step", Type::Union { union_id: 0 })]),
            record(11, &[("step", Type::Union { union_id: 1 })]),
        ];
        let unions = [
            Union {
                id: 0,
                arms: vec![obj(6), obj(9)],
            },
            Union {
                id: 1,
                arms: vec![obj(9), obj(7), obj(8)],
            },
        ];
        assert!(dynamic_view_pairs(&obj(10), &obj(11), &records, &unions).is_some());
        records[1] = record(1, &[("port", Type::Dyn), ("schema", Type::String)]);
        assert!(dynamic_view_pairs(&obj(10), &obj(11), &records, &unions).is_none());
    }
    #[test]
    fn reference_unions_view_across_checker_ids() {
        // raffel's USD spec: `Record<string, USDPathItem | { $ref: string }>`
        // laid out twice. The path item's optional `$ref` also fits the
        // reference arm by width; the identical reference arm and the
        // same-field path item arm are the unambiguous views.
        let optional_string = Type::Union { union_id: 0 };
        let dictionary = |id: usize, union_id: usize| {
            let mut record = record(id, &[]);
            record.index_value = Some(Type::Union { union_id });
            record
        };
        let records = vec![
            record(0, &[("$ref", Type::String)]),
            record(
                1,
                &[
                    ("$ref", optional_string.clone()),
                    ("summary", optional_string.clone()),
                ],
            ),
            record(
                2,
                &[
                    ("$ref", optional_string.clone()),
                    ("summary", optional_string.clone()),
                ],
            ),
            dictionary(3, 1),
            dictionary(4, 2),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::String, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 0 }, Type::Record { shape_id: 1 }],
            },
            Union {
                id: 2,
                arms: vec![Type::Record { shape_id: 0 }, Type::Record { shape_id: 2 }],
            },
        ];
        assert!(
            dynamic_view_pairs(
                &Type::Union { union_id: 1 },
                &Type::Union { union_id: 2 },
                &records,
                &unions,
            )
            .is_some()
        );
        assert!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 3 },
                &Type::Record { shape_id: 4 },
                &records,
                &unions,
            )
            .is_some()
        );
    }
    #[test]
    fn void_method_view_discards_only_the_result() {
        let method = |arg, ret| Type::Func {
            rest: false,
            params: vec![arg],
            ret: Box::new(ret),
        };
        let records = vec![
            record(0, &[("on", method(Type::String, Type::F64))]),
            record(1, &[("on", method(Type::String, Type::Void))]),
            record(2, &[("on", method(Type::Bool, Type::Void))]),
        ];
        let view = |from, to| {
            dynamic_view_pairs(
                &Type::Record { shape_id: from },
                &Type::Record { shape_id: to },
                &records,
                &[],
            )
        };
        assert!(view(0, 1).is_some());
        assert!(view(1, 0).is_none());
        assert!(view(0, 2).is_none());
    }

    #[test]
    fn checked_callable_view_discards_promise_fulfillment_for_void_result() {
        let callback = |result| Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(Type::Promise {
                inner: Box::new(result),
            }),
        };
        let records = vec![
            record(0, &[("write", callback(Type::Dyn))]),
            record(1, &[("write", callback(Type::Void))]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn recursive_response_views_share_well_known_symbol_fields_across_checker_ids() {
        let method = |ret| Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(ret),
        };
        let records = vec![
            record(
                0,
                &[
                    (
                        "blob",
                        method(Type::Promise {
                            inner: Box::new(Type::Record { shape_id: 2 }),
                        }),
                    ),
                    ("clone", method(Type::Record { shape_id: 0 })),
                    ("\u{fdd0}@asyncIterator@1756", method(Type::Dyn)),
                ],
            ),
            record(
                1,
                &[
                    (
                        "blob",
                        method(Type::Promise {
                            inner: Box::new(Type::Record { shape_id: 3 }),
                        }),
                    ),
                    ("clone", method(Type::Record { shape_id: 1 })),
                    ("\u{fdd0}@asyncIterator@3459", method(Type::Dyn)),
                ],
            ),
            record(2, &[("size", Type::F64)]),
            record(3, &[("size", Type::F64)]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn nested_dictionary_can_back_optional_flag_record() {
        let mut records = vec![
            record(0, &[("values", Type::Record { shape_id: 1 })]),
            record(1, &[]),
            record(2, &[("values", Type::Record { shape_id: 3 })]),
            record(3, &[("brief", Type::Union { union_id: 0 })]),
        ];
        records[1].index_value = Some(Type::Dyn);
        let unions = vec![Union {
            id: 0,
            arms: vec![Type::Bool, Type::Undefined],
        }];
        assert_eq!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 2 },
                &records,
                &unions,
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn equivalent_recursive_json_dictionaries_share_a_view() {
        let mut records = vec![record(0, &[]), record(1, &[])];
        records[0].index_value = Some(Type::Union { union_id: 0 });
        records[1].index_value = Some(Type::Union { union_id: 1 });
        let json_arms = |record_id, union_id| {
            vec![
                Type::Array {
                    elem: Box::new(Type::Union { union_id }),
                },
                Type::Bool,
                Type::F64,
                Type::Null,
                Type::Record {
                    shape_id: record_id,
                },
                Type::String,
            ]
        };
        let unions = vec![
            Union {
                id: 0,
                arms: json_arms(0, 0),
            },
            Union {
                id: 1,
                arms: json_arms(1, 1),
            },
        ];
        assert_eq!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &unions,
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn nested_indexed_records_with_named_fields_keep_an_array_view() {
        let mut records = vec![
            record(0, &[("failures", Type::Union { union_id: 0 })]),
            record(1, &[("name", Type::String)]),
            record(2, &[("failures", Type::Union { union_id: 1 })]),
            record(3, &[("name", Type::String)]),
        ];
        records[3].index_value = Some(Type::Dyn);
        let unions = vec![
            Union {
                id: 0,
                arms: vec![
                    Type::Array {
                        elem: Box::new(Type::Record { shape_id: 1 }),
                    },
                    Type::Undefined,
                ],
            },
            Union {
                id: 1,
                arms: vec![
                    Type::Undefined,
                    Type::Array {
                        elem: Box::new(Type::Record { shape_id: 3 }),
                    },
                ],
            },
        ];
        assert_eq!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 2 },
                &records,
                &unions
            ),
            Some(vec![(0, 0)])
        );
        records[3].fields[0].r#type = Type::F64;
        assert!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 2 },
                &records,
                &unions
            )
            .is_none()
        );
    }
    #[test]
    fn typed_dictionary_admits_an_empty_record_view() {
        let mut records = vec![record(0, &[]), record(1, &[])];
        records[0].index_value = Some(Type::Bool);
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn cached_views_preserve_modes_and_recursive_constraints() {
        let rec = |shape_id| Type::Record { shape_id };
        let records = [
            record(0, &[("next", rec(0)), ("value", Type::String)]),
            record(1, &[("next", rec(1)), ("value", Type::String)]),
            record(2, &[("next", rec(2)), ("value", Type::Bool)]),
            record(3, &[("next", rec(3))]),
            record(4, &[("v", rec(0))]),
            record(5, &[("v", Type::Union { union_id: 0 })]),
        ];
        let unions = [Union {
            id: 0,
            arms: vec![rec(1), Type::Undefined],
        }];
        let mut checks = ViewChecks::new(&records, &unions);
        for dynamic in [true, false, true] {
            for i in 0..records.len() {
                for j in 0..records.len() {
                    let expected =
                        ViewChecks::once(&records, &unions).pairs(&rec(i), &rec(j), dynamic);
                    let actual = checks.pairs(&rec(i), &rec(j), dynamic);
                    assert_eq!(actual, expected, "r{i} -> r{j}, dynamic={dynamic}");
                }
            }
            assert_eq!(checks.pairs(&rec(4), &rec(5), dynamic).is_some(), dynamic);
            assert!(checks.pairs(&rec(0), &rec(2), dynamic).is_none());
        }
        assert!(!checks.fields.is_empty());
        assert!(!checks.reaches.is_empty());
    }

    #[test]
    fn dynamic_optional_widening_preserves_static_invariants() {
        let array = Type::Array {
            elem: Box::new(Type::String),
        };
        let records = vec![
            record(0, &[("aliases", array.clone()), ("kind", Type::String)]),
            record(
                1,
                &[
                    ("aliases", Type::Union { union_id: 0 }),
                    ("kind", Type::String),
                ],
            ),
        ];
        let unions = vec![Union {
            id: 0,
            arms: vec![array, Type::Undefined],
        }];
        let source = Type::Record { shape_id: 0 };
        let target = Type::Record { shape_id: 1 };
        assert_eq!(view_pairs(&source, &target, &records, &unions), None);
        assert_eq!(
            dynamic_view_pairs(&source, &target, &records, &unions),
            Some(vec![(0, 0)])
        );
    }

    #[test]
    fn checked_view_can_restore_a_required_field_after_internal_optional_merge() {
        let records = vec![
            record(0, &[("name", Type::Union { union_id: 0 })]),
            record(1, &[("name", Type::String)]),
        ];
        let unions = vec![Union {
            id: 0,
            arms: vec![Type::String, Type::Undefined],
        }];
        let source = Type::Record { shape_id: 0 };
        let target = Type::Record { shape_id: 1 };
        assert_eq!(view_pairs(&source, &target, &records, &unions), None);
        assert_eq!(
            dynamic_view_pairs(&source, &target, &records, &unions),
            Some(vec![(0, 0)])
        );
    }

    #[test]
    fn width_view_preserves_an_exact_typed_set_field() {
        let strings = Type::Set {
            elem: Box::new(Type::String),
        };
        let records = vec![
            record(
                0,
                &[
                    ("names", strings.clone()),
                    ("label", Type::String),
                    ("extra", Type::Bool),
                ],
            ),
            record(1, &[("names", strings), ("label", Type::String)]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }

    #[test]
    fn erased_field_admits_a_checked_callable_view() {
        let callback = Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(Type::Dyn),
        };
        let records = vec![
            record(0, &[("toJSON", Type::Dyn)]),
            record(1, &[("toJSON", callback)]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }

    #[test]
    fn indexed_intersection_exposes_only_compatible_declared_fields() {
        let optional = Type::Union { union_id: 0 };
        let mut records = vec![
            record(0, &[("_index", optional.clone()), ("extra", Type::String)]),
            record(1, &[("_index", optional.clone())]),
            record(2, &[("_index", Type::F64)]),
            record(3, &[("another", optional.clone())]),
            record(4, &[("_index", optional)]),
        ];
        records[0].index_value = Some(Type::Dyn);
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::F64, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 1 }, Type::Record { shape_id: 4 }],
            },
        ];
        let source = Type::Record { shape_id: 0 };
        let target = Type::Record { shape_id: 1 };
        assert_eq!(
            view_pairs(&source, &target, &records, &unions),
            Some(vec![(0, 0)])
        );
        for refused in [
            Type::Record { shape_id: 2 },
            Type::Record { shape_id: 3 },
            Type::Union { union_id: 1 },
        ] {
            assert!(dynamic_view_pairs(&source, &refused, &records, &unions).is_none());
        }
        records[0].index_value = Some(Type::String);
        assert!(dynamic_view_pairs(&source, &target, &records, &unions).is_none());
    }

    #[test]
    fn closed_record_admits_same_fields_with_dynamic_index_view() {
        let mut records = vec![
            record(0, &[("schema", Type::F64), ("profile", Type::Dyn)]),
            record(1, &[("schema", Type::F64), ("profile", Type::Dyn)]),
        ];
        records[1].index_value = Some(Type::Dyn);
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn closed_record_admits_checked_optional_dictionary_union_view() {
        let mut records = vec![
            record(
                0,
                &[
                    ("DEBIAN_FRONTEND", Type::String),
                    ("NODE_ENV", Type::Union { union_id: 0 }),
                ],
            ),
            record(1, &[]),
        ];
        records[1].index_value = Some(Type::Union { union_id: 0 });
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::String, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 1 }, Type::Undefined],
            },
        ];
        let source = Type::Record { shape_id: 0 };
        let target = Type::Union { union_id: 1 };
        assert_eq!(view_pairs(&source, &target, &records, &unions), None);
        assert_eq!(
            dynamic_view_pairs(&source, &target, &records, &unions),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn dynamic_union_prefers_the_view_with_more_present_fields() {
        let callback = |ret| Type::Func {
            params: vec![Type::String],
            ret: Box::new(ret),
            rest: false,
        };
        let records = vec![
            record(
                0,
                &[("kind", Type::String), ("coerce", callback(Type::String))],
            ),
            record(
                1,
                &[
                    ("kind", Type::String),
                    ("aliases", Type::Union { union_id: 0 }),
                ],
            ),
            record(
                2,
                &[
                    ("kind", Type::String),
                    ("aliases", Type::Union { union_id: 0 }),
                    ("coerce", callback(Type::Dyn)),
                ],
            ),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![
                    Type::Array {
                        elem: Box::new(Type::String),
                    },
                    Type::Undefined,
                ],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 1 }, Type::Record { shape_id: 2 }],
            },
        ];
        assert_eq!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Union { union_id: 1 },
                &records,
                &unions
            ),
            Some(vec![(0, 1)])
        );
    }
    #[test]
    fn dynamic_union_prefers_complete_width_over_missing_optional_fields() {
        let records = vec![
            record(
                0,
                &[
                    ("indent", Type::F64),
                    ("offset", Type::F64),
                    ("source", Type::String),
                    ("type", Type::Dyn),
                ],
            ),
            record(
                1,
                &[
                    ("indent", Type::F64),
                    ("offset", Type::F64),
                    ("source", Type::String),
                    ("type", Type::String),
                ],
            ),
            record(
                2,
                &[
                    ("end", Type::Union { union_id: 0 }),
                    ("indent", Type::F64),
                    ("offset", Type::F64),
                    ("source", Type::String),
                    ("type", Type::String),
                ],
            ),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::String, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 1 }, Type::Record { shape_id: 2 }],
            },
        ];
        assert_eq!(
            dynamic_view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Union { union_id: 1 },
                &records,
                &unions,
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn invariant_width_views_map_tags_independently_of_destination_order() {
        let records = vec![
            record(0, &[("a", Type::String), ("extra", Type::Bool)]),
            record(1, &[("b", Type::F64), ("extra", Type::Bool)]),
            record(2, &[("b", Type::F64)]),
            record(3, &[("a", Type::String)]),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::Record { shape_id: 0 }, Type::Record { shape_id: 1 }],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 2 }, Type::Record { shape_id: 3 }],
            },
        ];
        assert_eq!(
            view_pairs(
                &Type::Union { union_id: 0 },
                &Type::Union { union_id: 1 },
                &records,
                &unions
            ),
            Some(vec![(0, 1), (1, 0)])
        );
    }
    #[test]
    fn callback_record_parameters_are_checked_contravariantly() {
        let callback = |shape_id| Type::Func {
            params: vec![Type::Record { shape_id }],
            ret: Box::new(Type::String),
            rest: false,
        };
        let records = vec![
            record(0, &[("source", Type::String)]),
            record(1, &[("source", Type::String), ("value", Type::String)]),
            record(2, &[("callback", callback(0))]),
            record(3, &[("callback", callback(1))]),
            record(4, &[("callback", callback(0))]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 2 },
                &Type::Record { shape_id: 3 },
                &records,
                &[]
            ),
            Some(vec![(0, 0)])
        );
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 3 },
                &Type::Record { shape_id: 2 },
                &records,
                &[]
            ),
            None
        );
        let unions = vec![Union {
            id: 0,
            arms: vec![Type::Record { shape_id: 3 }, Type::Record { shape_id: 4 }],
        }];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 2 },
                &Type::Union { union_id: 0 },
                &records,
                &unions
            ),
            Some(vec![(0, 1)])
        );
    }
    #[test]
    fn callback_width_fallback_keeps_existing_precise_union_arm() {
        let function = |params: Vec<Type>, ret: Type| Type::Func {
            params,
            ret: Box::new(ret),
            rest: false,
        };
        let identify = function(vec![Type::Dyn], Type::Bool);
        let records = vec![
            record(0, &[("source", Type::Dyn)]),
            record(1, &[("source", Type::Dyn), ("value", Type::Dyn)]),
            record(
                2,
                &[
                    ("format", Type::Dyn),
                    ("minFractionDigits", Type::Dyn),
                    ("tag", Type::Dyn),
                    ("value", Type::Dyn),
                ],
            ),
            record(3, &[("value", Type::Dyn)]),
            record(
                4,
                &[
                    ("createNode", Type::Dyn),
                    ("default", Type::Bool),
                    ("identify", identify.clone()),
                    ("resolve", Type::Dyn),
                    (
                        "stringify",
                        function(vec![Type::Record { shape_id: 0 }, Type::Dyn], Type::Dyn),
                    ),
                    ("tag", Type::String),
                    ("test", Type::Regex),
                ],
            ),
            record(
                5,
                &[
                    ("default", Type::Bool),
                    ("identify", identify.clone()),
                    ("resolve", Type::Dyn),
                    (
                        "stringify",
                        function(vec![Type::Record { shape_id: 1 }, Type::Dyn], Type::Dyn),
                    ),
                    ("tag", Type::String),
                    ("test", Type::Regex),
                ],
            ),
            record(
                6,
                &[
                    ("default", Type::Bool),
                    ("identify", identify.clone()),
                    ("resolve", function(vec![Type::Dyn], Type::F64)),
                    (
                        "stringify",
                        function(vec![Type::Record { shape_id: 2 }], Type::String),
                    ),
                    ("tag", Type::String),
                    ("test", Type::Regex),
                ],
            ),
            record(
                7,
                &[
                    ("default", Type::Bool),
                    ("identify", identify.clone()),
                    ("resolve", Type::Dyn),
                    (
                        "stringify",
                        function(vec![Type::Record { shape_id: 2 }], Type::String),
                    ),
                    ("tag", Type::String),
                    ("test", Type::Regex),
                ],
            ),
            record(
                8,
                &[
                    ("default", Type::Bool),
                    ("identify", identify),
                    ("resolve", function(vec![Type::Dyn], Type::Dyn)),
                    (
                        "stringify",
                        function(vec![Type::Record { shape_id: 3 }], Type::Dyn),
                    ),
                    ("tag", Type::String),
                    ("test", Type::Regex),
                ],
            ),
        ];
        let unions = vec![Union {
            id: 0,
            arms: vec![
                Type::Record { shape_id: 5 },
                Type::Record { shape_id: 7 },
                Type::Record { shape_id: 8 },
            ],
        }];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 4 },
                &Type::Union { union_id: 0 },
                &records,
                &unions
            ),
            Some(vec![(0, 0)])
        );
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 6 },
                &Type::Union { union_id: 0 },
                &records,
                &unions
            ),
            Some(vec![(0, 1)])
        );
    }
    #[test]
    fn callback_extra_arguments_prefer_the_unique_closest_view() {
        let function = |params: Vec<Type>, ret: Type| Type::Func {
            params,
            ret: Box::new(ret),
            rest: false,
        };
        let source = vec![
            ("format", Type::String),
            ("resolve", function(vec![Type::Dyn], Type::F64)),
            ("stringify", function(vec![Type::Dyn], Type::String)),
        ];
        let broad = vec![
            ("format", Type::String),
            (
                "resolve",
                function(
                    vec![Type::Dyn, Type::Dyn, Type::Dyn],
                    Type::Union { union_id: 0 },
                ),
            ),
            ("stringify", function(vec![Type::Dyn], Type::Dyn)),
        ];
        let precise = vec![
            ("format", Type::String),
            (
                "resolve",
                function(vec![Type::Dyn, Type::Dyn, Type::Dyn], Type::Dyn),
            ),
            ("stringify", function(vec![Type::Dyn], Type::String)),
        ];
        let records = vec![
            record(0, &source),
            record(1, &broad),
            record(2, &precise),
            record(3, &precise),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::Bigint, Type::F64],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 1 }, Type::Record { shape_id: 2 }],
            },
            Union {
                id: 2,
                arms: vec![Type::Record { shape_id: 2 }, Type::Record { shape_id: 3 }],
            },
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Union { union_id: 1 },
                &records,
                &unions
            ),
            Some(vec![(0, 1)])
        );
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Union { union_id: 2 },
                &records,
                &unions
            ),
            None
        );
    }
    #[test]
    fn views_refuse_field_changes_tuple_storage_and_ambiguous_targets() {
        let mut records = vec![
            record(0, &[("a", Type::String), ("extra", Type::Bool)]),
            record(1, &[("a", Type::F64)]),
            record(2, &[("a", Type::String)]),
        ];
        let unions = vec![Union {
            id: 0,
            arms: vec![Type::Record { shape_id: 0 }, Type::Record { shape_id: 2 }],
        }];
        assert!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &unions
            )
            .is_none()
        );
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Union { union_id: 0 },
                &records,
                &unions
            ),
            Some(vec![(0, 0)])
        );
        records[0].tuple = true;
        assert!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 2 },
                &records,
                &unions
            )
            .is_none()
        );
    }

    #[test]
    fn dynamic_fields_have_checked_narrow_views_and_concrete_fields_can_be_erased() {
        let records = vec![
            record(0, &[("width", Type::Dyn), ("height", Type::Dyn)]),
            record(1, &[("width", Type::F64), ("height", Type::F64)]),
            record(2, &[("width", Type::Dyn)]),
            record(3, &[("width", Type::Union { union_id: 0 })]),
        ];
        let unions = vec![Union {
            id: 0,
            arms: vec![Type::F64, Type::Undefined],
        }];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 1 },
                &Type::Record { shape_id: 0 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 2 },
                &Type::Record { shape_id: 3 },
                &records,
                &unions,
            ),
            Some(vec![(0, 0)])
        );
    }

    #[test]
    fn nested_closed_records_share_compatible_views() {
        let records = vec![
            record(0, &[("key", Type::String), ("extra", Type::Bool)]),
            record(1, &[("key", Type::String)]),
            record(2, &[("layers", Type::Record { shape_id: 0 })]),
            record(3, &[("layers", Type::Record { shape_id: 1 })]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 2 },
                &Type::Record { shape_id: 3 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn callable_records_share_views_across_promise_payload_projections() {
        let source_call = Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(Type::Promise {
                inner: Box::new(Type::Record { shape_id: 0 }),
            }),
        };
        let target_call = Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(Type::Promise {
                inner: Box::new(Type::Record { shape_id: 1 }),
            }),
        };
        let records = vec![
            record(0, &[("value", Type::String), ("extra", Type::Bool)]),
            record(1, &[("value", Type::String)]),
            record(2, &[("\0js-rust.call", source_call)]),
            record(3, &[("\0js-rust.call", target_call)]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 2 },
                &Type::Record { shape_id: 3 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn recursive_callable_payload_records_share_coinductive_views() {
        let slice = |shape_id| Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(Type::Record { shape_id }),
        };
        let blob = |shape_id| Type::Func {
            rest: false,
            params: vec![],
            ret: Box::new(Type::Promise {
                inner: Box::new(Type::Record { shape_id }),
            }),
        };
        let records = vec![
            record(0, &[("size", Type::F64), ("slice", slice(0))]),
            record(1, &[("size", Type::F64), ("slice", slice(1))]),
            record(2, &[("blob", blob(0))]),
            record(3, &[("blob", blob(1))]),
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 2 },
                &Type::Record { shape_id: 3 },
                &records,
                &[],
            ),
            Some(vec![(0, 0)])
        );
    }
    #[test]
    fn field_views_allow_unambiguous_union_widening_but_not_narrowing() {
        let records = vec![
            record(0, &[("protocol", Type::String)]),
            record(1, &[("protocol", Type::Union { union_id: 0 })]),
        ];
        let unions = vec![Union {
            id: 0,
            arms: vec![Type::String, Type::Bool],
        }];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &unions,
            ),
            Some(vec![(0, 0)])
        );
        assert!(
            view_pairs(
                &Type::Record { shape_id: 1 },
                &Type::Record { shape_id: 0 },
                &records,
                &unions,
            )
            .is_none()
        );
    }
    #[test]
    fn absent_optional_fields_preserve_nullable_view_mapping() {
        let optional = Type::Union { union_id: 0 };
        let records = vec![
            record(0, &[("width", optional.clone())]),
            record(1, &[("width", optional.clone()), ("height", optional)]),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::F64, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 0 }, Type::Undefined],
            },
            Union {
                id: 2,
                arms: vec![Type::Undefined, Type::Record { shape_id: 1 }],
            },
        ];
        assert_eq!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 1 },
                &records,
                &unions
            ),
            Some(vec![(0, 0)])
        );
        assert_eq!(
            view_pairs(
                &Type::Union { union_id: 1 },
                &Type::Union { union_id: 2 },
                &records,
                &unions
            ),
            Some(vec![(0, 1), (1, 0)])
        );
    }
    #[test]
    fn optional_views_refuse_mutable_changes_required_fields_and_nominal_targets() {
        let optional = Type::Union { union_id: 0 };
        let mut records = vec![
            record(0, &[("width", Type::F64)]),
            record(1, &[("width", optional.clone())]),
            record(2, &[("width", Type::F64), ("height", Type::F64)]),
            record(3, &[("width", Type::F64), ("height", optional.clone())]),
            record(4, &[("width", Type::F64), ("depth", optional.clone())]),
            record(5, &[("width", Type::F64), ("\0js-rust.call", optional)]),
        ];
        let unions = vec![
            Union {
                id: 0,
                arms: vec![Type::F64, Type::Undefined],
            },
            Union {
                id: 1,
                arms: vec![Type::Record { shape_id: 3 }, Type::Record { shape_id: 4 }],
            },
            Union {
                id: 2,
                arms: vec![
                    Type::Set {
                        elem: Box::new(Type::String),
                    },
                    Type::Undefined,
                ],
            },
        ];
        for shape_id in [1, 2, 5] {
            assert!(
                view_pairs(
                    &Type::Record { shape_id: 0 },
                    &Type::Record { shape_id },
                    &records,
                    &unions
                )
                .is_none()
            );
        }
        assert!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Union { union_id: 1 },
                &records,
                &unions
            )
            .is_none()
        );
        records.push(record(
            6,
            &[("width", Type::F64), ("set", Type::Union { union_id: 2 })],
        ));
        assert!(
            view_pairs(
                &Type::Record { shape_id: 0 },
                &Type::Record { shape_id: 6 },
                &records,
                &unions
            )
            .is_none()
        );
    }
}
