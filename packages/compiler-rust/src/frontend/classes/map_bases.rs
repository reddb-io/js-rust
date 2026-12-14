//! `class X extends Map` (graphql's `AccumulatorMap`): a native Map base whose
//! instances own one JavaScript Map in a hidden field. Typed member access on
//! an instance reuses the ordinary Map lowering over that backing store, and
//! erased instances reach the same store through the runtime.
use super::*;

pub(in crate::frontend) const CLASS: &str = "native_builtin_Map";
pub(in crate::frontend) const STORAGE: &str = "[[MapData]]";

/// Map.prototype members reached through a subclass instance.
const MEMBERS: &[&str] = &[
    "get", "set", "has", "delete", "clear", "forEach", "keys", "values", "entries", "size",
];

pub(in crate::frontend) fn storage_type() -> Type {
    Type::Map {
        key: Box::new(Type::Dyn),
        value: Box::new(Type::Dyn),
    }
}

impl Lowerer<'_> {
    /// The class base for `extends Map`, when `Map` is the standard global.
    /// Plain `new Map()` keeps its own representation; only heritage maps to
    /// the native base class.
    pub(super) fn map_base_heritage(&mut self, expression: Node) -> Option<usize> {
        if expression.kind() != SyntaxKind::Identifier || expression.text() != "Map" {
            return None;
        }
        let symbol = self.symbol(expression);
        if !self.primitive_symbol(symbol, "Map", None) {
            return None;
        }
        Some(self.map_base_class(expression))
    }

    fn map_base_class(&mut self, site: Node) -> usize {
        if let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == CLASS)
        {
            return index;
        }
        let index = self.classes.definitions.len();
        self.classes.definitions.push(Definition {
            node: Node::NIL,
            name: CLASS.into(),
            file: "<builtin>".into(),
            base: None,
            resolved: true,
            resolving: false,
            signature: None,
            token: None,
            captures: Vec::new(),
        });
        let loc = self.loc(site);
        self.classes.layouts.push(Some(ir::Class {
            name: CLASS.into(),
            js_name: "Map".into(),
            runtime: false,
            base: None,
            // Class slots are dynamic; the slot holds the JavaScript Map.
            fields: vec![ir::Field {
                name: STORAGE.into(),
                r#type: Type::Dyn,
            }],
            captures: vec![],
            methods: vec![],
            method_names: vec![],
            symbol_methods: vec![],
            symbol_brand: None,
            loc,
        }));
        index
    }

    /// Whether a user class in the chain below the native Map base declares
    /// `name` itself (an override shadows the Map member).
    fn map_subclass_declares(&self, class_name: &str, name: &str) -> bool {
        let mut index = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == class_name);
        for _ in 0..=self.classes.definitions.len() {
            let Some(current) = index else {
                return false;
            };
            let definition = &self.classes.definitions[current];
            if definition.node.is_nil() {
                return false;
            }
            if definition.node.members().into_iter().any(|member| {
                member.kind() != SyntaxKind::Constructor
                    && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                    && !member.name().is_nil()
                    && member.name().kind() != SyntaxKind::ComputedPropertyName
                    && member.name().text() == name
            }) {
                return true;
            }
            index = definition.base;
        }
        false
    }

    /// The instance's backing Map when `ty` is a Map subclass that does not
    /// shadow `member`.
    pub(in crate::frontend) fn map_subclass_member(&self, ty: &Type, member: &str) -> bool {
        matches!(ty, Type::Object { class_name }
            if class_name != CLASS
                && self.classes.subclass(class_name, CLASS)
                && MEMBERS.contains(&member)
                && !self.map_subclass_declares(class_name, member))
    }

    pub(in crate::frontend) fn map_subclass_instance(&self, ty: &Type) -> bool {
        matches!(ty, Type::Object { class_name }
            if class_name != CLASS && self.classes.subclass(class_name, CLASS))
    }

    pub(in crate::frontend) fn map_subclass_storage(
        &mut self,
        receiver: Expr,
        site: Node,
    ) -> Result<Expr, String> {
        let receiver = self.coerce(
            receiver,
            Type::Object {
                class_name: CLASS.into(),
            },
            site,
        )?;
        Ok(Expr::DynCheck {
            value: Box::new(Expr::FieldGet {
                obj: Box::new(receiver),
                class_name: CLASS.into(),
                field: STORAGE.into(),
                r#type: Type::Dyn,
                loc: self.loc(site),
            }),
            r#type: storage_type(),
            loc: self.loc(site),
        })
    }

    /// `this.get(key)` / `fields.add(...)` / `groups.set(k, v)` on a typed
    /// Map subclass instance: Map members operate on the backing store.
    /// `set` returns the instance itself, as Map.prototype.set returns `this`.
    pub(in crate::frontend) fn map_subclass_call(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !member.question_dot_token().is_nil()
            || member.name().kind() != SyntaxKind::Identifier
        {
            return Ok(None);
        }
        let name = member.name().text().to_string();
        if name == "size" {
            return Ok(None);
        }
        let receiver_node = member.expression();
        let represented = if receiver_node.kind() == SyntaxKind::ThisKeyword {
            self.instance_this
                .as_ref()
                .map(|local| local.r#type.clone())
        } else {
            self.ty(receiver_node).ok()
        };
        if !represented
            .as_ref()
            .is_some_and(|ty| self.map_subclass_member(ty, &name))
        {
            return Ok(None);
        }
        let receiver = self.expression(receiver_node)?;
        if !self.map_subclass_member(&receiver.ty(), &name) {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if name == "set" {
            let mut statements = Vec::new();
            let receiver = self.update_temp(receiver, &mut statements, receiver_node);
            let storage = self.map_subclass_storage(receiver.clone(), receiver_node)?;
            let call = self.map_intrinsic(node, storage, "set", arguments)?;
            statements.push(Stmt::Expression {
                expr: call,
                loc: self.loc(node),
            });
            let ty = receiver.ty();
            return Ok(Some(Expr::Sequence {
                stmts: statements,
                result: Box::new(receiver),
                r#type: ty,
                loc: self.loc(node),
            }));
        }
        let storage = self.map_subclass_storage(receiver, receiver_node)?;
        self.map_intrinsic(node, storage, &name, arguments)
            .map(Some)
    }
}
