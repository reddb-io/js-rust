//! `class X extends Map` (graphql's `AccumulatorMap`): a native Map base whose
//! instances own one JavaScript Map in a hidden field. Typed member access on
//! an instance reuses the ordinary Map lowering over that backing store, and
//! erased instances reach the same store through the runtime.
use super::*;

pub(in crate::frontend) const CLASS: &str = "native_builtin_Map";
pub(in crate::frontend) const STORAGE: &str = "[[MapData]]";

pub(in crate::frontend) const UINT8: &str = "native_builtin_Uint8Array";
pub(in crate::frontend) const BYTES: &str = "[[TypedArrayData]]";

/// %TypedArray%.prototype methods a `Uint8Array` subclass inherits and the
/// erased typed array dispatch answers.
const TYPED_METHODS: &[&str] = &[
    "set",
    "subarray",
    "slice",
    "fill",
    "copyWithin",
    "indexOf",
    "includes",
    "at",
    "join",
    "toString",
];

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
    /// Only heritage uses hidden storage. Ordinary collection construction
    /// retains its native representation.
    pub(super) fn collection_base_heritage(&mut self, expression: Node) -> Option<usize> {
        if expression.kind() != SyntaxKind::Identifier {
            return None;
        }
        let name = expression.text();
        let (class, field) = match name {
            "Map" => (CLASS, STORAGE),
            "Uint8Array" if parameter_abi::is_javascript(expression) => (UINT8, BYTES),
            _ => return None,
        };
        let symbol = self.symbol(expression);
        if !self.primitive_symbol(symbol, name, None) {
            return None;
        }
        if let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == class)
        {
            return Some(index);
        }
        let index = self.classes.definitions.len();
        self.classes.definitions.push(Definition {
            node: Node::NIL,
            name: class.into(),
            file: "<builtin>".into(),
            base: None,
            resolved: true,
            resolving: false,
            signature: None,
            token: None,
            captures: Vec::new(),
        });
        let loc = self.loc(expression);
        self.classes.layouts.push(Some(ir::Class {
            name: class.into(),
            js_name: name.into(),
            runtime: false,
            base: None,
            // Class slots are dynamic; the slot owns the backing collection.
            fields: vec![ir::Field {
                name: field.into(),
                r#type: Type::Dyn,
            }],
            captures: vec![],
            methods: vec![],
            static_names: vec![],
            method_names: vec![],
            symbol_methods: vec![],
            symbol_brand: None,
            loc,
        }));
        Some(index)
    }

    /// A user-declared property shadows the inherited collection member.
    fn collection_subclass_declares(&self, class_name: &str, name: &str) -> bool {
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

    /// `view[i]` on a `class X extends Uint8Array` instance addresses its
    /// typed array, never a class field.
    pub(in crate::frontend) fn byte_subclass_element(
        &mut self,
        class_name: &str,
        key: Node,
    ) -> bool {
        self.classes.subclass(class_name, UINT8)
            && (self
                .literal_property_key(key)
                .is_some_and(|key| key.parse::<usize>().is_ok())
                || self.ty(key).ok() == Some(Type::F64))
    }

    pub(in crate::frontend) fn byte_subclass_property(
        &mut self,
        receiver: &Expr,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let name = node.name().text();
        if !matches!(name, "length" | "byteLength" | "byteOffset" | "buffer")
            || !matches!(receiver.ty(), Type::Object { class_name }
                if self.classes.subclass(&class_name, UINT8)
                    && !self.collection_subclass_declares(&class_name, name))
        {
            return Ok(None);
        }
        let obj = self.coerce(
            receiver.clone(),
            Type::Object {
                class_name: UINT8.into(),
            },
            node.expression(),
        )?;
        let data = Expr::FieldGet {
            obj: Box::new(obj),
            class_name: UINT8.into(),
            field: BYTES.into(),
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        let key = Expr::StrLit {
            value: name.into(),
            r#type: Type::String,
            loc: self.loc(node),
        };
        let value = self.dynamic_get(node, data, key);
        if name == "buffer" {
            return Ok(Some(value));
        }
        self.coerce(value, Type::F64, node).map(Some)
    }

    /// `subarray` on an instance constructs its own class at run time, so the
    /// program needs the dispatch `new ctor(buffer, offset, length)` uses.
    pub(super) fn byte_species_constructor(&mut self, site: Node) -> Result<(), String> {
        self.ensure_exception_classes(site)?;
        let types = vec![Type::Dyn, Type::String, Type::Dyn, Type::Dyn, Type::Dyn];
        let helper =
            helpers::Helper::new("byte_species_construct", types, Type::Dyn, self.loc(site));
        let name = self.install_helper(helper.function);
        if !self
            .dynamic_constructors
            .iter()
            .any(|(existing, _, _)| *existing == name)
        {
            self.dynamic_constructors.push((name, Some(3), site));
        }
        Ok(())
    }

    pub(in crate::frontend) fn byte_subclass_instance(&self, ty: &Type) -> bool {
        matches!(ty, Type::Object { class_name } if self.classes.subclass(class_name, UINT8))
    }

    fn byte_subclass_member(&self, ty: &Type, member: &str) -> bool {
        matches!(ty, Type::Object { class_name }
            if self.classes.subclass(class_name, UINT8)
                && TYPED_METHODS.contains(&member)
                && !self.collection_subclass_declares(class_name, member))
    }

    /// `view.subarray(..)` on a subclass instance creates another instance of
    /// its class (species), so the binding keeps that live value.
    pub(in crate::frontend) fn byte_subclass_species_call(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.is_nil()
            || node.kind() != SyntaxKind::CallExpression
            || node.expression().kind() != SyntaxKind::PropertyAccessExpression
        {
            return false;
        }
        let member = node.expression();
        let name = member.name().text();
        matches!(name, "subarray" | "slice")
            && (self.byte_species_value(member.expression())
                || self
                    .ty(member.expression())
                    .is_ok_and(|ty| self.byte_subclass_member(&ty, name)))
    }

    /// A value the checker types as plain bytes that is still the instance a
    /// `subarray` constructed: its methods must be looked up on it.
    fn byte_species_value(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            return self.byte_species_bindings.contains(&symbol);
        }
        self.byte_subclass_species_call(node)
    }

    /// Inherited typed array methods run on the instance itself, which owns
    /// the bytes and names the class that `subarray` must construct.
    pub(in crate::frontend) fn byte_subclass_call(
        &mut self,
        node: Node,
    ) -> Result<Option<Expr>, String> {
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !member.question_dot_token().is_nil()
            || member.name().kind() != SyntaxKind::Identifier
            || !TYPED_METHODS.contains(&member.name().text())
            || node
                .arguments()
                .into_iter()
                .any(|argument| argument.kind() == SyntaxKind::SpreadElement)
        {
            return Ok(None);
        }
        let name = member.name().text().to_string();
        let receiver_node = member.expression();
        let represented = if receiver_node.kind() == SyntaxKind::ThisKeyword {
            self.instance_this
                .as_ref()
                .map(|local| local.r#type.clone())
        } else {
            self.ty(receiver_node).ok()
        };
        let species = self.byte_species_value(receiver_node);
        if !species
            && !represented
                .as_ref()
                .is_some_and(|ty| self.byte_subclass_member(ty, &name))
        {
            return Ok(None);
        }
        let receiver = self.expression(receiver_node)?;
        if !(species && receiver.ty() == Type::Dyn)
            && !self.byte_subclass_member(&receiver.ty(), &name)
        {
            return Ok(None);
        }
        let mut statements = Vec::new();
        let receiver = self.update_temp(receiver, &mut statements, receiver_node);
        let erased = self.coerce(receiver.clone(), Type::Dyn, receiver_node)?;
        let args = self.dynamic_call_arguments(node)?;
        let call = Expr::DynInvoke {
            recv: Box::new(erased),
            method: name.clone(),
            callee_name: name.clone(),
            optional: false,
            args,
            r#type: Type::Dyn,
            loc: self.loc(node),
        };
        let result = if matches!(name.as_str(), "fill" | "copyWithin") {
            // Both return `this`.
            statements.push(Stmt::Expression {
                expr: call,
                loc: self.loc(node),
            });
            receiver
        } else if matches!(name.as_str(), "indexOf" | "includes" | "join" | "toString") {
            let ty = self.ty(node)?;
            self.coerce(call, ty, node)?
        } else {
            call
        };
        let ty = result.ty();
        Ok(Some(Expr::Sequence {
            stmts: statements,
            result: Box::new(result),
            r#type: ty,
            loc: self.loc(node),
        }))
    }

    /// The instance's backing Map when `ty` is a Map subclass that does not
    /// shadow `member`.
    pub(in crate::frontend) fn map_subclass_member(&self, ty: &Type, member: &str) -> bool {
        matches!(ty, Type::Object { class_name }
            if class_name != CLASS
                && self.classes.subclass(class_name, CLASS)
                && MEMBERS.contains(&member)
                && !self.collection_subclass_declares(class_name, member))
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

    /// Whether `super.member` in the current method reaches the Map method.
    fn super_map_member(&self, member: &str) -> bool {
        let Some(Type::Object { class_name }) = self
            .instance_this
            .as_ref()
            .map(|local| local.r#type.clone())
        else {
            return false;
        };
        let base = self
            .classes
            .definition_index_for_name(&class_name)
            .and_then(|index| self.classes.definitions[index].base);
        MEMBERS.contains(&member)
            && base.is_some_and(|base| {
                let name = &self.classes.definitions[base].name;
                name == CLASS
                    || (self.classes.subclass(name, CLASS)
                        && !self.collection_subclass_declares(name, member))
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
        let from_super = receiver_node.kind() == SyntaxKind::SuperKeyword;
        if from_super && !self.super_map_member(&name) {
            return Ok(None);
        }
        let represented = if from_super || receiver_node.kind() == SyntaxKind::ThisKeyword {
            self.instance_this
                .as_ref()
                .map(|local| local.r#type.clone())
        } else {
            self.ty(receiver_node).ok()
        };
        if !from_super
            && !represented
                .as_ref()
                .is_some_and(|ty| self.map_subclass_member(ty, &name))
        {
            return Ok(None);
        }
        let receiver = if from_super {
            self.this_expression(receiver_node)?
        } else {
            self.expression(receiver_node)?
        };
        if !from_super && !self.map_subclass_member(&receiver.ty(), &name) {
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
