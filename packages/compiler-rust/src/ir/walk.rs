//! Exhaustive owned-IR traversal, including types of temporary expressions.
use super::*;
impl Stmt {
    pub(crate) fn contains_await(&self) -> bool {
        let mut found = false;
        statements(std::slice::from_ref(self), &mut |expr| {
            found |= matches!(expr, Expr::Await { .. });
        });
        found
    }
}
impl Function {
    pub fn visit_expressions(&self, visitor: &mut impl FnMut(&Expr)) {
        statements(&self.body, visitor);
    }
    /// The same traversal for a body that is not yet part of a function.
    pub(crate) fn visit_body(body: &[Stmt], visitor: &mut impl FnMut(&Expr)) {
        statements(body, visitor);
    }
    /// An explicit receiver is a hidden backend parameter, never a source slot.
    pub fn reads_receiver(&self) -> bool {
        let mut found = false;
        self.visit_expressions(&mut |value| {
            found |= matches!(value, Expr::LibCall { r#fn, .. } if r#fn == "dyn.this");
        });
        found
    }
}
impl Module {
    pub fn visit_expressions(&self, visitor: &mut impl FnMut(&Expr)) {
        for function in &self.functions {
            statements(&function.body, visitor);
        }
    }
}
fn statements(body: &[Stmt], visitor: &mut impl FnMut(&Expr)) {
    for statement in body {
        match statement {
            Stmt::GeneratorForOf {
                generator, body, ..
            } => {
                expression(generator, visitor);
                statements(body, visitor);
            }
            Stmt::Switch { disc, cases, .. } => {
                expression(disc, visitor);
                for case in cases {
                    if let Some(test) = &case.test {
                        expression(test, visitor);
                    }
                    statements(&case.body, visitor);
                }
            }
            Stmt::Throw { value, .. } => expression(value, visitor),
            Stmt::ArraySet {
                arr, index, value, ..
            }
            | Stmt::BytesSet {
                arr, index, value, ..
            } => {
                expression(arr, visitor);
                expression(index, visitor);
                expression(value, visitor);
            }
            Stmt::ArraySetLength { arr, length, .. } => {
                expression(arr, visitor);
                expression(length, visitor);
            }
            Stmt::TryCatch {
                try_body,
                catch_body,
                finally_body,
                ..
            } => {
                statements(try_body, visitor);
                if let Some(body) = catch_body {
                    statements(body, visitor);
                }
                if let Some(body) = finally_body {
                    statements(body, visitor);
                }
            }
            Stmt::FieldSet { obj, value, .. } | Stmt::RecordSet { obj, value, .. } => {
                expression(obj, visitor);
                expression(value, visitor);
            }
            Stmt::RecordKeySet {
                obj, key, value, ..
            } => {
                expression(obj, visitor);
                expression(key, visitor);
                expression(value, visitor);
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::VarDecl { init, .. } => expression(init, visitor),
            Stmt::Assign { value, .. } => expression(value, visitor),
            Stmt::Expression { expr, .. } => expression(expr, visitor),
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    expression(value, visitor);
                }
            }
            Stmt::While { cond, body, .. } => {
                expression(cond, visitor);
                statements(body, visitor);
            }
            Stmt::If {
                cond, then, else_, ..
            } => {
                expression(cond, visitor);
                statements(then, visitor);
                if let Some(other) = else_ {
                    statements(other, visitor);
                }
            }
            Stmt::Block { body, .. } => statements(body, visitor),
        }
    }
}
pub(super) fn expression(value: &Expr, visitor: &mut impl FnMut(&Expr)) {
    visitor(value);
    match value {
        Expr::Yield { value, .. }
        | Expr::YieldStar {
            generator: value, ..
        }
        | Expr::Await { value, .. }
        | Expr::CaughtToDyn { value, .. }
        | Expr::CaughtNarrow { value, .. }
        | Expr::CaughtTest { value, .. }
        | Expr::DynFrom { value, .. }
        | Expr::DynCheck { value, .. }
        | Expr::DynIterN { value, .. }
        | Expr::DynTest { value, .. }
        | Expr::Upcast { value, .. }
        | Expr::Downcast { value, .. }
        | Expr::InstanceOf { value, .. }
        | Expr::UnionWrap { value, .. }
        | Expr::UnionNarrow { value, .. }
        | Expr::UnionProject { value, .. }
        | Expr::UnionIsTag { value, .. }
        | Expr::FieldGet { obj: value, .. }
        | Expr::RecordGet { obj: value, .. }
        | Expr::Unary { operand: value, .. }
        | Expr::ToString { operand: value, .. } => expression(value, visitor),
        Expr::GeneratorNext {
            generator, value, ..
        } => {
            expression(generator, visitor);
            expression(value, visitor);
        }
        Expr::GeneratorReturn {
            generator, value, ..
        } => {
            expression(generator, visitor);
            if let Some(value) = value {
                expression(value, visitor);
            }
        }
        Expr::DynScalarEq { left, right, .. }
        | Expr::DynLooseEq { left, right, .. }
        | Expr::Logical { left, right, .. }
        | Expr::StrEq { left, right, .. }
        | Expr::StrConcat { left, right, .. }
        | Expr::UnionEq { left, right, .. }
        | Expr::Bin { left, right, .. }
        | Expr::DynKeyGet {
            value: left,
            key: right,
            ..
        }
        | Expr::RecordKeyGet {
            obj: left,
            key: right,
            ..
        }
        | Expr::ArrayGet {
            arr: left,
            index: right,
            ..
        } => {
            expression(left, visitor);
            expression(right, visitor);
        }
        Expr::DynInvoke { recv, args, .. }
        | Expr::DynCall {
            callee: recv, args, ..
        }
        | Expr::NewValue {
            callee: recv, args, ..
        }
        | Expr::BytesIntrinsic {
            receiver: recv,
            args,
            ..
        }
        | Expr::RegexIntrinsic {
            receiver: recv,
            args,
            ..
        }
        | Expr::MapIntrinsic {
            receiver: recv,
            args,
            ..
        }
        | Expr::StringIntrinsic {
            receiver: recv,
            args,
            ..
        }
        | Expr::ArrayIntrinsic {
            receiver: recv,
            args,
            ..
        }
        | Expr::SetIntrinsic {
            receiver: recv,
            args,
            ..
        }
        | Expr::CallValue {
            callee: recv, args, ..
        } => {
            expression(recv, visitor);
            for arg in args {
                expression(arg, visitor);
            }
        }
        Expr::VirtualCall { args, .. }
        | Expr::New { args, .. }
        | Expr::LibCall { args, .. }
        | Expr::Intrinsic { args, .. }
        | Expr::Call { args, .. }
        | Expr::ArrayLit { elems: args, .. }
        | Expr::DynArrLit { elems: args, .. } => {
            for arg in args {
                expression(arg, visitor);
            }
        }
        Expr::DynObjLit { fields, .. } => {
            for field in fields {
                expression(&field.key, visitor);
                expression(&field.value, visitor);
            }
        }
        Expr::Sequence { stmts, result, .. } => {
            statements(stmts, visitor);
            expression(result, visitor);
        }
        Expr::RecordLit { fields, .. } => {
            for field in fields {
                expression(&field.value, visitor);
            }
        }
        Expr::MapNew { seed, .. } => {
            for pair in seed {
                expression(&pair.key, visitor);
                expression(&pair.value, visitor);
            }
        }
        Expr::BytesNew { source: seed, .. } | Expr::SetNew { seed, .. } => {
            if let Some(seed) = seed {
                expression(seed, visitor);
            }
        }
        Expr::Ternary {
            cond, then, else_, ..
        } => {
            expression(cond, visitor);
            expression(then, visitor);
            expression(else_, visitor);
        }
        Expr::ClassCreate {
            parent, captures, ..
        } => {
            if let Some(parent) = parent {
                expression(parent, visitor);
            }
            for capture in captures {
                expression(capture, visitor);
            }
        }
        Expr::ClassRef { .. }
        | Expr::RegexLit { .. }
        | Expr::Closure { .. }
        | Expr::UnitLit { .. }
        | Expr::NumLit { .. }
        | Expr::StrLit { .. }
        | Expr::BoolLit { .. }
        | Expr::VarRef { .. } => {}
    }
}

impl Expr {
    /// The callable-data slot is a projection; only a source member owns this.
    pub fn call_receiver(&self) -> Option<&Expr> {
        match self {
            Self::DynCheck { value, .. }
            | Self::DynFrom { value, .. }
            | Self::UnionNarrow { value, .. }
            | Self::UnionProject { value, .. }
            | Self::Upcast { value, .. }
            | Self::Downcast { value, .. } => value.call_receiver(),
            Self::RecordGet { obj, field, .. } if field == "\0js-rust.call" => obj.call_receiver(),
            Self::RecordGet { obj, .. }
            | Self::RecordKeyGet { obj, .. }
            | Self::FieldGet { obj, .. } => Some(obj),
            Self::DynKeyGet { value, .. } => Some(value),
            _ => None,
        }
    }
}
