//! Side-effect-free literal property-key conversion shared by native aggregates.
use super::*;

#[derive(PartialEq)]
enum KeyContext {
    StringOnly,
    Dynamic,
}

impl Lowerer<'_> {
    // Property names use ECMAScript NumberToString, including radix spellings,
    // rounded large literals, exponent thresholds and negative zero.
    pub(super) fn literal_property_key(&self, node: Node) -> Option<String> {
        if node.is_nil() {
            return None;
        }
        match node.kind() {
            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => {
                Some(node.text().into())
            }
            SyntaxKind::NumericLiteral => {
                Some(source_frontend::jsnum::from_string(&node.text().replace('_', "")).to_string())
            }
            SyntaxKind::PrefixUnaryExpression
                if node.operand().kind() == SyntaxKind::NumericLiteral =>
            {
                let n =
                    source_frontend::jsnum::from_string(&node.operand().text().replace('_', ""))
                        .value();
                match node.operator() {
                    SyntaxKind::MinusToken => {
                        Some(source_frontend::jsnum::Number::new(-n).to_string())
                    }
                    SyntaxKind::PlusToken => {
                        Some(source_frontend::jsnum::Number::new(n).to_string())
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
    pub(super) fn data_property_name(&self, node: Node) -> Option<String> {
        if node.is_nil() {
            return None;
        }
        if node.kind() == SyntaxKind::Identifier {
            Some(node.text().into())
        } else {
            self.literal_property_key(node)
        }
    }
    pub(super) fn property_key_expression(&mut self, node: Node) -> Result<Expr, String> {
        self.represented_property_key(node, KeyContext::StringOnly)
    }

    /// The key of a literal's own property or of a write.
    pub(super) fn dynamic_property_key_expression(&mut self, node: Node) -> Result<Expr, String> {
        self.represented_property_key(node, KeyContext::Dynamic)
    }

    pub(super) fn dynamic_read_key_expression(&mut self, node: Node) -> Result<Expr, String> {
        self.represented_property_key(node, KeyContext::Dynamic)
    }

    fn represented_property_key(
        &mut self,
        node: Node,
        context: KeyContext,
    ) -> Result<Expr, String> {
        if node.is_nil() {
            return Err("property key expression is missing".into());
        }
        if let Some(value) = self.literal_property_key(node) {
            Ok(Expr::StrLit {
                value,
                r#type: Type::String,
                loc: self.loc(node),
            })
        } else {
            // Type-only assertions do not perform ToPropertyKey or erase
            // observable object conversion hooks.
            let value = self.primitive_operand(node)?;
            // Under ToPropertyKey, an ordinary declared JS function defaults
            // to the original source text. An own toString takes precedence.
            if matches!(value.ty(), Type::Func { .. })
                && parameter_abi::is_javascript(node)
                && node.kind() == SyntaxKind::Identifier
                && let id = self.checker.get_symbol_at_location(node, false)
                && id.0 != 0
                && let declaration = self.checker.sym(id).value_declaration
                && !declaration.is_nil()
                && declaration.kind() == SyntaxKind::FunctionDeclaration
                && parameter_abi::is_javascript(declaration)
            {
                let file = source_frontend::prelude::get_source_file_of_node(declaration);
                let text = source_frontend::prelude::source_file_text(file);
                let start = source_frontend::prelude::get_token_pos_of_node(
                    declaration,
                    file,
                    false,
                )
                .max(0) as usize;
                let source = text
                    .get(start..declaration.end().max(0) as usize)
                    .ok_or_else(|| self.refuse(node, "function key source is unavailable"))?;
                return Ok(Expr::LibCall {
                    r#fn: "dyn.declaredFunctionKey".into(),
                    args: vec![
                        self.coerce(value, Type::Dyn, node)?,
                        Expr::StrLit {
                            value: source.into(),
                            r#type: Type::String,
                            loc: self.loc(node),
                        },
                    ],
                    r#type: Type::String,
                    loc: self.loc(node),
                });
            }
            if context == KeyContext::Dynamic && matches!(value.ty(), Type::Symbol | Type::Dyn) {
                // The operation owns primitive ToPropertyKey conversion and
                // symbol dispatch. A checked string cast would reject numeric
                // loop indices carried by JavaScript/any local storage.
                Ok(value)
            } else if context != KeyContext::StringOnly
                && matches!(value.ty(), Type::Union { .. })
                && self.native_type_contains(&value.ty(), |ty| matches!(ty, Type::Symbol))
            {
                // A Proxy trap's `prop: string | symbol` (raffel's component
                // logger reads `target[prop]`): the key crosses as a dynamic
                // value so DynKeyGet dispatches symbols instead of
                // demanding a string.
                self.coerce(value, Type::Dyn, node)
            } else if value.ty() == Type::Dyn {
                // ToPropertyKey of an erased primitive (`x[i] = v` with a
                // numeric JavaScript index): stringify instead of demanding
                // an already-string key; canonical numeric strings still
                // address typed-array elements.
                self.string_value(value, node, strings::Context::Template)
            } else if value.ty() == Type::F64 {
                // Object keys use NumberToString, not Map's numeric identity.
                Ok(Expr::ToString {
                    operand: Box::new(value),
                    r#type: Type::String,
                    loc: self.loc(node),
                })
            } else if !self.native_type_contains(&value.ty(), |ty| {
                !matches!(
                    ty,
                    Type::String
                        | Type::Bigint
                        | Type::Bool
                        | Type::Null
                        | Type::Undefined
                        | Type::F64
                        | Type::Union { .. }
                )
            }) {
                // Property keys stringify represented primitives. This is
                // separate from SameValueZero queries in Map/Set containers.
                self.string_value(value, node, strings::Context::Template)
            } else {
                self.coerce(value, Type::String, node)
            }
        }
    }
}
