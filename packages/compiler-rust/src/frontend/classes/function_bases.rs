//! `class Queue extends EventEmitter` where `EventEmitter` is an ordinary
//! JavaScript constructor function.
//!
//! The function owns no native instance layout. Its place in the class graph
//! is one native base without fields, whose constructor calls the function on
//! the new instance. The definition links the class and its prototype to the
//! function, so inherited members, `instanceof` and `super` follow the live
//! objects.
use super::*;

pub(super) const CLASS: &str = "native_builtin_FunctionBase";

impl Lowerer<'_> {
    /// The native base of a class whose heritage expression evaluates to a
    /// constructor function, as far as its origin shows.
    pub(super) fn function_base_class(&mut self, expression: Node) -> Option<usize> {
        self.origin_function(expression)?;
        if let Some(index) = self
            .classes
            .definitions
            .iter()
            .position(|definition| definition.name == CLASS)
        {
            return Some(index);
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
        let loc = self.loc(expression);
        self.classes.layouts.push(Some(ir::Class {
            name: CLASS.into(),
            js_name: "Function".into(),
            runtime: false,
            base: None,
            fields: vec![],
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

    /// The heritage expression of a class that directly extends a function.
    pub(super) fn function_heritage(&mut self, index: usize) -> Option<Node> {
        let definition = &self.classes.definitions[index];
        let node = definition.node;
        let base = definition.base?;
        if self.classes.definitions[base].name != CLASS {
            return None;
        }
        let clause = node
            .heritage_clauses()
            .nodes()
            .into_iter()
            .find(|clause| clause.token() == SyntaxKind::ExtendsKeyword)?;
        Some(clause.types().nodes().into_iter().next()?.expression())
    }

    /// Evaluates the heritage once and links the class to the function.
    pub(super) fn extend_function(
        &mut self,
        node: Node,
        heritage: Node,
        class: Expr,
    ) -> Result<Stmt, String> {
        let class = self.coerce(class, Type::Dyn, node)?;
        let function = self.expected_expression(heritage, Type::Dyn)?;
        Ok(Stmt::Expression {
            expr: Expr::LibCall {
                r#fn: "class.extendFunction".into(),
                args: vec![class, function],
                r#type: Type::Void,
                loc: self.loc(node),
            },
            loc: self.loc(node),
        })
    }

    /// Whether a class inherits from a constructor function.
    pub(super) fn function_based(&self, index: usize) -> bool {
        let name = &self.classes.definitions[index].name;
        name != CLASS && self.classes.subclass(name, CLASS)
    }

    /// `super.name` in an instance member of `index`: the live property of the
    /// home object's prototype, read with the receiver as `this`.
    pub(super) fn function_super_member(
        &mut self,
        index: usize,
        site: Node,
        name: &str,
    ) -> Result<Expr, String> {
        let key = Expr::StrLit {
            value: name.into(),
            r#type: Type::String,
            loc: self.loc(site),
        };
        self.super_member(index, site, key)
    }

    /// `super[key]` in an instance member of `index`, read from the prototype
    /// that its home object inherits.
    pub(in crate::frontend) fn super_member(
        &mut self,
        index: usize,
        site: Node,
        key: Expr,
    ) -> Result<Expr, String> {
        let loc = self.loc(site);
        let object = self.this_expression(site)?;
        let object = self.coerce(object, self.classes.object(index), site)?;
        let home = Expr::LibCall {
            r#fn: "class.lexicalConstructor".into(),
            args: vec![object.clone()],
            r#type: Type::Classval {
                class_name: self.classes.definitions[index].name.clone(),
            },
            loc: loc.clone(),
        };
        let receiver = self.coerce(object, Type::Dyn, site)?;
        Ok(Expr::LibCall {
            r#fn: "class.superMember".into(),
            args: vec![
                home,
                key,
                receiver,
            ],
            r#type: Type::Dyn,
            loc,
        })
    }

    /// `super.name(...args)` for a member that no source class declares.
    pub(super) fn function_super_call(
        &mut self,
        index: usize,
        call: Node,
        name: &str,
    ) -> Result<Expr, String> {
        let site = call.expression().expression();
        let member = self.function_super_member(index, site, name)?;
        let receiver = self.this_expression(site)?;
        let receiver = self.coerce(receiver, Type::Dyn, site)?;
        let arguments = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let mut packed = self.rest_method_arguments(call, &[arguments], true)?;
        let packed = packed
            .pop()
            .ok_or_else(|| self.refuse(call, "super call has no argument list"))?;
        let packed = self.coerce(packed, Type::Dyn, call)?;
        Ok(Expr::DynInvoke {
            recv: Box::new(member),
            method: "apply".into(),
            callee_name: format!("(intermediate value).{name}"),
            optional: false,
            args: vec![receiver, packed],
            r#type: Type::Dyn,
            loc: self.loc(call),
        })
    }

    /// The base constructor: `(instance, arguments)` runs the function that
    /// the instance's class extends.
    pub(super) fn function_base_constructor(&mut self, index: usize) -> Function {
        let loc = self.classes.layouts[index].as_ref().unwrap().loc.clone();
        let object = self.classes.object(index);
        let arguments = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let name = format!("%{CLASS}.constructor");
        let mut function = helpers::Helper::new(
            &name,
            vec![object.clone(), arguments.clone()],
            Type::Void,
            loc.clone(),
        )
        .function;
        function.name = name;
        function.body.push(Stmt::Expression {
            expr: Expr::LibCall {
                r#fn: "class.superFunction".into(),
                args: vec![
                    Expr::VarRef {
                        local_id: "p0".into(),
                        r#type: object,
                        loc: loc.clone(),
                    },
                    Expr::VarRef {
                        local_id: "p1".into(),
                        r#type: arguments,
                        loc: loc.clone(),
                    },
                ],
                r#type: Type::Void,
                loc: loc.clone(),
            },
            loc,
        });
        function
    }
}
