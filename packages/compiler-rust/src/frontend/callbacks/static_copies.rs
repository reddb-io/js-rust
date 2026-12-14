//! Prove when a const export captures a receiver-independent class property.
//! This is a proof about values at module initialization, not the type of
//! the property. A later write to the class cannot replace a copied const.
use super::*;
use source_frontend::prelude::{SymbolId, get_source_file_of_node};

#[derive(Default)]
struct Prefix {
    classes: HashMap<u32, HashSet<String>>,
    strings: HashSet<u32>,
    exports: HashSet<u32>,
}

fn string_literal(value: Node) -> bool {
    matches!(
        value.kind(),
        SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
    )
}

impl Lowerer<'_> {
    pub(super) fn receiver_free_static_copy(&mut self, value: Node) -> bool {
        let declaration = value.parent();
        if declaration.kind() != SyntaxKind::VariableDeclaration
            || !declaration.parent().flags().intersects(NodeFlags::CONST)
            || value.expression().kind() != SyntaxKind::Identifier
            || !parameter_abi::is_javascript(value)
        {
            return false;
        }
        let file = get_source_file_of_node(value);
        if declaration.parent().parent().parent() != file || commonjs::is_module(file) {
            return false;
        }
        let key = declarations::Key::of(file);
        if !self.namespace_values.static_copies.contains_key(&key) {
            let mut prefix = Prefix::default();
            for statement in file.statements() {
                // Past an unknown effect even a previously known class can
                // have been patched by an alias or a reentrant importer.
                if !self.scan_static_copy_statement(statement, &mut prefix) {
                    break;
                }
            }
            self.namespace_values
                .static_copies
                .insert(key.clone(), prefix.exports);
        }
        let symbol = self.symbol(declaration.name());
        self.namespace_values.static_copies[&key].contains(&symbol)
    }

    fn scan_static_copy_statement(&mut self, statement: Node, prefix: &mut Prefix) -> bool {
        match statement.kind() {
            SyntaxKind::ImportDeclaration
            | SyntaxKind::ExportDeclaration
            | SyntaxKind::FunctionDeclaration
            | SyntaxKind::EmptyStatement => true,
            SyntaxKind::ClassDeclaration => {
                // Plain local classes only. Reject any static initializer,
                // accessor (including inherited setters) or computed name.
                if statement.name().is_nil()
                    || statement
                        .modifiers()
                        .nodes()
                        .into_iter()
                        .any(|m| m.kind() == SyntaxKind::Decorator)
                {
                    return false;
                }
                for heritage in statement.heritage_clauses().nodes() {
                    for base in heritage.types().nodes() {
                        let parent = base.expression();
                        if parent.kind() != SyntaxKind::Identifier
                            || !prefix.classes.contains_key(&self.symbol(parent))
                        {
                            return false;
                        }
                    }
                }
                let mut methods = HashSet::new();
                for member in statement.members() {
                    if member.kind() == SyntaxKind::Constructor {
                        continue;
                    }
                    if !matches!(
                        member.kind(),
                        SyntaxKind::MethodDeclaration
                            | SyntaxKind::GetAccessor
                            | SyntaxKind::SetAccessor
                            | SyntaxKind::PropertyDeclaration
                    ) || member.name().kind() == SyntaxKind::ComputedPropertyName
                        || member
                            .modifiers()
                            .nodes()
                            .into_iter()
                            .any(|m| m.kind() == SyntaxKind::Decorator)
                    {
                        return false;
                    }
                    if member.modifier_flags().intersects(ModifierFlags::STATIC) {
                        if member.kind() != SyntaxKind::MethodDeclaration || member.body().is_nil()
                        {
                            return false;
                        }
                        let key = member.name().text().to_string();
                        if receivers::reads_this(member) {
                            methods.remove(&key);
                        } else {
                            methods.insert(key);
                        }
                    }
                }
                let symbol = self.symbol(statement.name());
                symbol != 0 && prefix.classes.insert(symbol, methods).is_none()
            }
            SyntaxKind::ExpressionStatement if self.is_compiled_enum_statement(statement) => true,
            SyntaxKind::ExpressionStatement => {
                let write = statement.expression();
                if string_literal(write) {
                    return true;
                }
                if write.kind() != SyntaxKind::BinaryExpression
                    || write.operator_token().kind() != SyntaxKind::EqualsToken
                    || write.left().kind() != SyntaxKind::PropertyAccessExpression
                    || write.left().expression().kind() != SyntaxKind::Identifier
                {
                    return false;
                }
                let class = self.symbol(write.left().expression());
                let key = write.left().name().text().to_string();
                let Some(methods) = prefix.classes.get_mut(&class) else {
                    return false;
                };
                if matches!(
                    key.as_str(),
                    "__proto__" | "prototype" | "caller" | "arguments"
                ) {
                    return false;
                }
                let rhs = receivers::reference_node(write.right());
                let safe = match rhs.kind() {
                    SyntaxKind::ArrowFunction => true,
                    SyntaxKind::FunctionExpression => !receivers::reads_this(rhs),
                    SyntaxKind::Identifier => {
                        let symbol = self.symbol(rhs);
                        if symbol == 0 {
                            return false;
                        }
                        let implementation = self.checker.sym(SymbolId(symbol)).value_declaration;
                        !implementation.is_nil()
                            && implementation.kind() == SyntaxKind::FunctionDeclaration
                            && implementation.parent() == statement.parent()
                            && !implementation.body().is_nil()
                            && !receivers::reads_this(implementation)
                    }
                    _ => return false,
                };
                if safe {
                    methods.insert(key);
                } else {
                    methods.remove(&key);
                }
                true
            }
            SyntaxKind::VariableStatement => {
                let list = statement.declaration_list();
                for declaration in list.declarations().nodes() {
                    let name = declaration.name();
                    if name.kind() != SyntaxKind::Identifier {
                        return false;
                    }
                    let init = declaration.initializer();
                    if init.is_nil() {
                        continue;
                    }
                    if !list.flags().intersects(NodeFlags::CONST) {
                        return false;
                    }
                    let symbol = self.symbol(name);
                    if string_literal(init) {
                        prefix.strings.insert(symbol);
                    } else if self.known_static_copy(init, prefix) {
                        prefix.exports.insert(symbol);
                    } else if !self.inert_static_copy_initializer(init, prefix) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn known_static_copy(&mut self, value: Node, prefix: &Prefix) -> bool {
        value.kind() == SyntaxKind::PropertyAccessExpression
            && value.expression().kind() == SyntaxKind::Identifier
            && prefix
                .classes
                .get(&self.symbol(value.expression()))
                .is_some_and(|methods| methods.contains::<str>(value.name().text().as_ref()))
    }

    // Accept only expressions that cannot run user code while the module
    // is initializing. In particular, property reads may invoke getters.
    fn inert_static_copy_initializer(&mut self, value: Node, prefix: &Prefix) -> bool {
        let value = receivers::reference_node(value);
        match value.kind() {
            SyntaxKind::ArrowFunction
            | SyntaxKind::FunctionExpression
            | SyntaxKind::RegularExpressionLiteral
            | SyntaxKind::NumericLiteral
            | SyntaxKind::TrueKeyword
            | SyntaxKind::FalseKeyword
            | SyntaxKind::NullKeyword => true,
            SyntaxKind::CallExpression => {
                self.standard_symbol(value.expression())
                    && value.arguments().into_iter().all(string_literal)
            }
            SyntaxKind::NewExpression if value.expression().kind() == SyntaxKind::Identifier => {
                let callee = self.symbol(value.expression());
                self.regex_symbol(callee)
                    && value.arguments().into_iter().all(|arg| {
                        string_literal(arg)
                            || (arg.kind() == SyntaxKind::TemplateExpression
                                && arg.template_spans().nodes().into_iter().all(|span| {
                                    let item = span.expression();
                                    item.kind() == SyntaxKind::Identifier
                                        && prefix.strings.contains(&self.symbol(item))
                                }))
                    })
            }
            SyntaxKind::ObjectLiteralExpression => value.properties().into_iter().all(|prop| {
                prop.kind() == SyntaxKind::PropertyAssignment
                    && prop.name().kind() == SyntaxKind::Identifier
                    && self.known_static_copy(prop.initializer(), prefix)
            }),
            _ => false,
        }
    }
}
