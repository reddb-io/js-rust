//! Cycle-safe queries over owned native type layouts.
use super::*;
mod cache;
mod resolution;
pub(super) use cache::TypeCache;
pub(super) use resolution::{Checkpoint, LayoutKind, Resolution, trace_unions};
impl Lowerer<'_> {
    /// Declaration pairing builds a separate checker graph. Recursive records
    /// reserve IDs before their fields are known, so identical graphs can end
    /// up with different IDs. Pick the execution layout *before* allocating a
    /// local. This never converts or widens an existing mutable container.
    pub(super) fn same_projected_layout(&self, checked: &Type, execution: &Type) -> bool {
        fn same(this: &Lowerer<'_>, a: &Type, b: &Type, seen: &mut HashSet<(Type, Type)>) -> bool {
            if a == b {
                return true;
            }
            match (a, b) {
                (Type::Record { shape_id: x }, Type::Record { shape_id: y }) => {
                    if [*x, *y].iter().any(|id| {
                        let ty = Type::Record { shape_id: *id };
                        this.callables.contains_key(id)
                            || this.enum_shape(*id)
                            || this.is_data_view(&ty)
                            || this.namespace_capsule(&ty)
                            || this.pending_layout(&ty)
                    }) {
                        return false;
                    }
                    if !seen.insert((a.clone(), b.clone())) {
                        return true;
                    }
                    let (x, y) = (&this.records[*x], &this.records[*y]);
                    x.tuple == y.tuple
                        && x.declared_order == y.declared_order
                        && x.fields.len() == y.fields.len()
                        && x.fields.iter().zip(&y.fields).all(|(s, t)| {
                            s.name == t.name && same(this, &s.r#type, &t.r#type, seen)
                        })
                        && match (&x.index_value, &y.index_value) {
                            (None, None) => true,
                            (Some(s), Some(t)) => same(this, s, t, seen),
                            _ => false,
                        }
                }
                (Type::Union { union_id: x }, Type::Union { union_id: y }) => {
                    let (x, y) = (&this.unions[*x].arms, &this.unions[*y].arms);
                    if x.is_empty() || x.len() != y.len() {
                        return false;
                    }
                    // Interning sorts arms by ID. Shared arms may move relative
                    // to the freshly reserved ones in the execution graph.
                    // Compare only the unmatched arms in their original order.
                    !seen.insert((a.clone(), b.clone()))
                        || x.iter()
                            .filter(|s| !y.contains(s))
                            .zip(y.iter().filter(|t| !x.contains(t)))
                            .all(|(s, t)| same(this, s, t, seen))
                }
                (Type::Array { elem: x }, Type::Array { elem: y }) => same(this, x, y, seen),
                (Type::Map { key: k, value: x }, Type::Map { key: l, value: y }) => {
                    same(this, k, l, seen) && same(this, x, y, seen)
                }
                (
                    Type::Func {
                        rest: r,
                        params: x,
                        ret: s,
                    },
                    Type::Func {
                        rest: q,
                        params: y,
                        ret: t,
                    },
                ) => {
                    r == q
                        && x.len() == y.len()
                        && x.iter().zip(y).all(|(x, y)| same(this, x, y, seen))
                        && same(this, s, t, seen)
                }
                _ => false,
            }
        }
        same(self, checked, execution, &mut HashSet::new())
    }

    /// Like `native_type_contains`, but a nominal class instance is an opaque
    /// owning handle: erasing it keeps its fields native, so they are not
    /// visited. Records, arrays, unions and callables are still traversed.
    pub(super) fn native_value_contains(
        &self,
        ty: &Type,
        predicate: impl Fn(&Type) -> bool,
    ) -> bool {
        fn visit(
            lowerer: &Lowerer<'_>,
            predicate: &impl Fn(&Type) -> bool,
            ty: &Type,
            seen: &mut HashSet<Type>,
        ) -> bool {
            if !seen.insert(ty.clone()) {
                return false;
            }
            if predicate(ty) {
                return true;
            }
            match ty {
                Type::Array { elem } | Type::Set { elem } | Type::Promise { inner: elem } => {
                    visit(lowerer, predicate, elem, seen)
                }
                Type::Map { key, value } => {
                    visit(lowerer, predicate, key, seen) || visit(lowerer, predicate, value, seen)
                }
                Type::Func { params, ret, .. } => {
                    params.iter().any(|t| visit(lowerer, predicate, t, seen))
                        || visit(lowerer, predicate, ret, seen)
                }
                Type::Union { union_id } => lowerer.unions[*union_id]
                    .arms
                    .iter()
                    .any(|t| visit(lowerer, predicate, t, seen)),
                Type::Record { shape_id } => {
                    let record = &lowerer.records[*shape_id];
                    record
                        .fields
                        .iter()
                        .any(|f| visit(lowerer, predicate, &f.r#type, seen))
                        || record
                            .index_value
                            .as_ref()
                            .is_some_and(|t| visit(lowerer, predicate, t, seen))
                }
                _ => false,
            }
        }
        visit(self, &predicate, ty, &mut HashSet::new())
    }

    pub(super) fn native_type_contains(
        &self,
        ty: &Type,
        predicate: impl Fn(&Type) -> bool,
    ) -> bool {
        fn visit(
            lowerer: &Lowerer<'_>,
            predicate: &impl Fn(&Type) -> bool,
            ty: &Type,
            seen: &mut HashSet<Type>,
        ) -> bool {
            if !seen.insert(ty.clone()) {
                return false;
            }
            if predicate(ty) {
                return true;
            }
            match ty {
                Type::Array { elem } | Type::Set { elem } | Type::Promise { inner: elem } => {
                    visit(lowerer, predicate, elem, seen)
                }
                Type::Generator {
                    yield_type,
                    return_type,
                    next_type,
                    ..
                } => {
                    visit(lowerer, predicate, yield_type, seen)
                        || visit(lowerer, predicate, return_type, seen)
                        || visit(lowerer, predicate, next_type, seen)
                }
                Type::Map { key, value } => {
                    visit(lowerer, predicate, key, seen) || visit(lowerer, predicate, value, seen)
                }
                Type::Func { params, ret, .. } => {
                    params.iter().any(|t| visit(lowerer, predicate, t, seen))
                        || visit(lowerer, predicate, ret, seen)
                }
                Type::Union { union_id } => lowerer.unions[*union_id]
                    .arms
                    .iter()
                    .any(|t| visit(lowerer, predicate, t, seen)),
                Type::Object { class_name } => lowerer
                    .classes
                    .layouts
                    .iter()
                    .flatten()
                    .find(|c| c.name == *class_name)
                    .is_some_and(|c| {
                        c.fields
                            .iter()
                            .any(|f| visit(lowerer, predicate, &f.r#type, seen))
                    }),
                Type::Record { shape_id } => {
                    let record = &lowerer.records[*shape_id];
                    record
                        .fields
                        .iter()
                        .any(|f| visit(lowerer, predicate, &f.r#type, seen))
                        || record
                            .index_value
                            .as_ref()
                            .is_some_and(|t| visit(lowerer, predicate, t, seen))
                }
                _ => false,
            }
        }
        visit(self, &predicate, ty, &mut HashSet::new())
    }
}
