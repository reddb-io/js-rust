//! Follows a JavaScript value to the declaration that produces it.
//!
//! Bundlers route exports through tables of getters, copied namespaces,
//! destructured bindings and wrapper functions, where the checker only sees
//! `any`. The result is a candidate, not a proof: the caller compares it with
//! the value it meets at run time.
use super::*;
use std::rc::Rc;

/// The longest chain of bindings, calls and properties that is followed.
const DEPTH: usize = 32;

/// `name = value` and `owner.name = value` writes, `call(name, { ... })`
/// export tables and `call(source, name)` copies of one source file, by name.
#[derive(Default)]
struct FileIndex {
    /// Possible calls to a local factory, including namespace reads through
    /// a bundler's detached `(0, exports.factory)` expression.
    calls: HashMap<String, Vec<Node>>,
    /// The value of a plain assignment, or `None` for any other write.
    writes: HashMap<String, Vec<(Node, Option<Node>)>>,
    members: HashMap<(String, String), Vec<(Node, Node)>>,
    tables: HashMap<String, Vec<(Node, Node)>>,
    /// Statements that pass a binding to a function next to other values, as
    /// `__exportStar(require("./other"), exports)` does.
    copies: HashMap<String, Vec<(Node, Node)>>,
}

#[derive(Clone, Default)]
pub(in crate::frontend) struct Origins {
    files: HashMap<Node, Rc<FileIndex>>,
    /// A mixin can precede the declaration of its parent in the file. Keep
    /// the source node until all classes have been inventoried.
    mixin_bases: HashMap<Node, Node>,
    classes: HashMap<Node, Option<usize>>,
    functions: HashMap<Node, Option<Node>>,
}

/// The call being followed: its arguments, its `this`, and its caller.
struct Scope<'a> {
    arguments: Vec<(u32, Node)>,
    receiver: Option<Origin>,
    outer: Option<&'a Scope<'a>>,
}

#[derive(Clone, Copy)]
enum Origin {
    /// The class, function or object literal itself.
    Value(Node),
    /// An object the class constructs.
    Instance(Node),
    /// A class that Node provides.
    Native(usize),
}

impl Origin {
    fn value(self, accept: impl Fn(Node) -> bool) -> Option<Node> {
        match self {
            Self::Value(node) if accept(node) => Some(node),
            _ => None,
        }
    }
}

fn class_like(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
    )
}

fn object_literal(node: Node) -> bool {
    node.kind() == SyntaxKind::ObjectLiteralExpression
}

/// `Some(value)` when the identifier is the target of a plain `name = value`
/// and `None` inside the option for any other write to it.
fn write(node: Node) -> Option<Option<Node>> {
    let mut current = node;
    loop {
        let parent = current.parent();
        if parent.is_nil() {
            return None;
        }
        match parent.kind() {
            SyntaxKind::BinaryExpression
                if parent.left() == current
                    && local_storage::local_assignment_operator(parent.operator_token().kind()) =>
            {
                let plain =
                    current == node && parent.operator_token().kind() == SyntaxKind::EqualsToken;
                return Some(plain.then(|| parent.right()));
            }
            SyntaxKind::PrefixUnaryExpression | SyntaxKind::PostfixUnaryExpression
                if matches!(
                    parent.operator(),
                    SyntaxKind::PlusPlusToken | SyntaxKind::MinusMinusToken
                ) =>
            {
                return Some(None);
            }
            SyntaxKind::ForInStatement | SyntaxKind::ForOfStatement
                if parent.initializer() == current =>
            {
                return Some(None);
            }
            // Destructuring targets.
            SyntaxKind::ArrayLiteralExpression
            | SyntaxKind::ObjectLiteralExpression
            | SyntaxKind::SpreadElement
            | SyntaxKind::SpreadAssignment
            | SyntaxKind::ShorthandPropertyAssignment
            | SyntaxKind::ParenthesizedExpression => current = parent,
            SyntaxKind::PropertyAssignment if parent.initializer() == current => {
                current = parent;
            }
            _ => return None,
        }
    }
}

fn index_file(node: Node, index: &mut FileIndex) {
    match node.kind() {
        SyntaxKind::Identifier => {
            if let Some(value) = write(node) {
                index
                    .writes
                    .entry(node.text().to_owned())
                    .or_default()
                    .push((node, value));
            }
        }
        SyntaxKind::BinaryExpression
            if node.operator_token().kind() == SyntaxKind::EqualsToken
                && node.left().kind() == SyntaxKind::PropertyAccessExpression
                && node.left().expression().kind() == SyntaxKind::Identifier =>
        {
            let owner = node.left().expression();
            let name = node.left().name().text().to_owned();
            index
                .members
                .entry((owner.text().to_owned(), name))
                .or_default()
                .push((owner, node.right()));
        }
        SyntaxKind::CallExpression => {
            let mut callee = primitives::primitive_source(node.expression());
            if callee.kind() == SyntaxKind::BinaryExpression
                && callee.operator_token().kind() == SyntaxKind::CommaToken
            {
                callee = primitives::primitive_source(callee.right());
            }
            if callee.kind() == SyntaxKind::PropertyAccessExpression {
                callee = callee.name();
            }
            if callee.kind() == SyntaxKind::Identifier {
                index
                    .calls
                    .entry(callee.text().to_owned())
                    .or_default()
                    .push(node);
            }
            let arguments = node.arguments().into_iter().take(3).collect::<Vec<_>>();
            if let [target, table, ..] = arguments.as_slice()
                && target.kind() == SyntaxKind::Identifier
                && table.kind() == SyntaxKind::ObjectLiteralExpression
            {
                index
                    .tables
                    .entry(target.text().to_owned())
                    .or_default()
                    .push((*target, *table));
            }
            // `Object.defineProperty(owner, "name", { get: () => value })`.
            if let [target, name, descriptor] = arguments.as_slice()
                && target.kind() == SyntaxKind::Identifier
                && name.kind() == SyntaxKind::StringLiteral
                && descriptor.kind() == SyntaxKind::ObjectLiteralExpression
                && let Some(value) = described_value(*descriptor)
            {
                index
                    .members
                    .entry((target.text().to_owned(), name.text().to_owned()))
                    .or_default()
                    .push((*target, value));
            }
            if arguments.len() > 1 && node.parent().kind() == SyntaxKind::ExpressionStatement {
                for target in &arguments {
                    if target.kind() == SyntaxKind::Identifier {
                        index
                            .copies
                            .entry(target.text().to_owned())
                            .or_default()
                            .push((*target, node));
                    }
                }
            }
        }
        _ => {}
    }
    node.for_each_child(&mut |child| {
        index_file(child, index);
        false
    });
}

fn function_like(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration
            | SyntaxKind::FunctionExpression
            | SyntaxKind::ArrowFunction
            | SyntaxKind::MethodDeclaration
            | SyntaxKind::GetAccessor
    )
}

/// An ordinary function, which `new` can call.
fn constructor_function(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration | SyntaxKind::FunctionExpression
    ) && !node.modifier_flags().intersects(ModifierFlags::ASYNC)
        && node.asterisk_token().is_nil()
}

/// The only value a function returns.
fn returned_value(function: Node) -> Option<Node> {
    fn collect(node: Node, values: &mut Vec<Node>) {
        if function_like(node) || class_like(node) {
            return;
        }
        if node.kind() == SyntaxKind::ReturnStatement {
            values.push(node.expression());
            return;
        }
        node.for_each_child(&mut |child| {
            collect(child, values);
            false
        });
    }
    let body = function.body();
    if body.is_nil() {
        return None;
    }
    if body.kind() != SyntaxKind::Block {
        return Some(body);
    }
    let mut values = Vec::new();
    body.for_each_child(&mut |child| {
        collect(child, &mut values);
        false
    });
    match values.as_slice() {
        [value] if !value.is_nil() => Some(*value),
        _ => None,
    }
}

/// The value of the property a descriptor literal defines.
fn described_value(descriptor: Node) -> Option<Node> {
    literal_member(descriptor, "value").or_else(|| {
        let mut getter = primitives::primitive_source(literal_member(descriptor, "get")?);
        // Bundlers that keep function names wrap the function:
        // `get: __name(function () { return value; }, "get")`.
        if getter.kind() == SyntaxKind::CallExpression {
            getter = primitives::primitive_source(getter.arguments().into_iter().next()?);
        }
        (function_like(getter) && getter.parameters().is_empty())
            .then(|| returned_value(getter))
            .flatten()
    })
}

/// The value of a property an object literal writes.
fn literal_member(literal: Node, name: &str) -> Option<Node> {
    literal
        .properties()
        .into_iter()
        .filter(|property| {
            !property.name().is_nil()
                && property.name().kind() != SyntaxKind::ComputedPropertyName
                && property.name().text() == name
        })
        .last()
        .and_then(|property| match property.kind() {
            SyntaxKind::PropertyAssignment => Some(property.initializer()),
            SyntaxKind::ShorthandPropertyAssignment => Some(property.name()),
            SyntaxKind::MethodDeclaration => Some(property),
            SyntaxKind::GetAccessor => returned_value(property),
            _ => None,
        })
}

impl Lowerer<'_> {
    /// Find the layout selected by the direct calls of a JavaScript class
    /// factory. The name is only an index: follow the callee through bindings,
    /// namespace exports and wrappers to establish which factory it invokes.
    /// A call through another alias still has to pass the class-value check
    /// when the heritage expression runs.
    pub(super) fn register_mixin_base(&mut self, heritage: Node) -> Option<()> {
        if !parameter_abi::is_javascript(heritage) {
            return None;
        }
        let symbol = self.symbol(heritage);
        let parameter = self.checker.sym(SymbolId(symbol)).value_declaration;
        let factory = parameter.parent();
        if !matches!(
            factory.kind(),
            SyntaxKind::ArrowFunction
                | SyntaxKind::FunctionExpression
                | SyntaxKind::FunctionDeclaration
        ) || !parameter.dot_dot_dot_token().is_nil()
            || !parameter.initializer().is_nil()
            || !self.binding_writes(parameter, symbol).is_empty()
        {
            return None;
        }
        let slot = factory
            .parameters()
            .into_iter()
            .position(|p| p == parameter)?;
        let mut binding = factory.parent();
        // A name-preserving wrapper such as `__name(fn, "factory")`.
        if binding.kind() == SyntaxKind::CallExpression {
            binding = binding.parent();
        }
        let name = if factory.kind() == SyntaxKind::FunctionDeclaration {
            factory.name()
        } else if binding.kind() == SyntaxKind::VariableDeclaration {
            binding.name()
        } else {
            return None;
        };
        if name.is_nil() || name.kind() != SyntaxKind::Identifier {
            return None;
        }
        let index = self.origin_index(factory);
        let mut base = None;
        for &call in index.calls.get(name.text())? {
            if !matches!(self.callee(call, None, DEPTH), Some((target, _)) if target == factory) {
                continue;
            }
            let argument = call
                .arguments()
                .into_iter()
                .take_while(|argument| argument.kind() != SyntaxKind::SpreadElement)
                .nth(slot)?;
            let parent = self
                .origin(argument, None, DEPTH)?
                .value(|node| class_like(node) || constructor_function(node))?;
            if base.is_some_and(|previous| previous != parent) {
                return None;
            }
            base = Some(parent);
        }
        self.origins.mixin_bases.insert(heritage, base?);
        Some(())
    }

    pub(super) fn mixin_base(&self, heritage: Node) -> Option<Node> {
        self.origins.mixin_bases.get(&heritage).copied()
    }

    fn origin_index(&mut self, node: Node) -> Rc<FileIndex> {
        let file = get_source_file_of_node(node);
        if let Some(index) = self.origins.files.get(&file) {
            return index.clone();
        }
        let mut index = FileIndex::default();
        index_file(file, &mut index);
        let index = Rc::new(index);
        self.origins.files.insert(file, index.clone());
        index
    }

    /// Every write to a binding after its declaration.
    pub(super) fn binding_writes(&mut self, declaration: Node, symbol: u32) -> Vec<Option<Node>> {
        let index = self.origin_index(declaration);
        let Some(writes) = index.writes.get(declaration.name().text()) else {
            return Vec::new();
        };
        writes
            .iter()
            .filter(|(target, _)| self.symbol(*target) == symbol)
            .map(|(_, value)| *value)
            .collect()
    }

    /// The only value a variable ever holds.
    pub(super) fn sole_value(&mut self, declaration: Node, symbol: u32) -> Option<Node> {
        let initializer = declaration.initializer();
        match (
            initializer.is_nil(),
            self.binding_writes(declaration, symbol).as_slice(),
        ) {
            (false, []) => Some(initializer),
            (true, [value]) => *value,
            _ => None,
        }
    }

    /// The class, function or object literal that produces a value.
    fn origin(&mut self, node: Node, scope: Option<&Scope<'_>>, depth: usize) -> Option<Origin> {
        let node = primitives::primitive_source(node);
        let depth = depth.checked_sub(1)?;
        if node.is_nil() {
            return None;
        }
        match node.kind() {
            _ if class_like(node) || function_like(node) || object_literal(node) => {
                Some(Origin::Value(node))
            }
            SyntaxKind::BinaryExpression
                if matches!(
                    node.operator_token().kind(),
                    SyntaxKind::CommaToken | SyntaxKind::EqualsToken
                ) =>
            {
                self.origin(node.right(), scope, depth)
            }
            SyntaxKind::ThisKeyword => scope?.receiver,
            SyntaxKind::NewExpression => self
                .origin(node.expression(), scope, depth)?
                .value(class_like)
                .map(Origin::Instance),
            SyntaxKind::Identifier => self.binding_origin(node, scope, depth),
            SyntaxKind::PropertyAccessExpression => {
                let name = node.name().text().to_owned();
                self.property_origin(node.expression(), &name, scope, depth)
            }
            SyntaxKind::CallExpression => {
                if let Some(target) = self.defined_object(node) {
                    return self.origin(target, scope, depth);
                }
                if let Some(exports) = self.module_exports(node) {
                    return self.origin(exports, None, depth);
                }
                let (value, inner) = self.call_result(node, scope, depth)?;
                self.origin(value, Some(&inner), depth)
            }
            _ => None,
        }
    }

    /// The function a call invokes, with its receiver.
    fn callee(
        &mut self,
        call: Node,
        scope: Option<&Scope<'_>>,
        depth: usize,
    ) -> Option<(Node, Option<Origin>)> {
        let callee = primitives::primitive_source(call.expression());
        if callee.kind() == SyntaxKind::PropertyAccessExpression {
            let name = callee.name().text().to_owned();
            match self.origin(callee.expression(), scope, depth) {
                Some(receiver @ Origin::Instance(class)) => {
                    let method = self.class_method(class, &name, false, depth)?;
                    return Some((method, Some(receiver)));
                }
                Some(receiver @ Origin::Value(class)) if class_like(class) => {
                    let method = self.class_method(class, &name, true, depth)?;
                    return Some((method, Some(receiver)));
                }
                _ => {}
            }
        }
        let function = self.origin(callee, scope, depth)?.value(function_like)?;
        Some((function, None))
    }

    /// The expression a call evaluates to, and the scope to read it in.
    fn call_result<'a>(
        &mut self,
        call: Node,
        scope: Option<&'a Scope<'a>>,
        depth: usize,
    ) -> Option<(Node, Scope<'a>)> {
        let (function, receiver) = self.callee(call, scope, depth)?;
        let value = returned_value(function)?;
        let arguments = function
            .parameters()
            .into_iter()
            .zip(call.arguments())
            .take_while(|(_, argument)| argument.kind() != SyntaxKind::SpreadElement)
            .filter(|(parameter, _)| parameter.name().kind() == SyntaxKind::Identifier)
            .map(|(parameter, argument)| (self.symbol(parameter.name()), argument))
            .collect();
        Some((
            value,
            Scope {
                arguments,
                receiver,
                outer: scope,
            },
        ))
    }

    /// A method of a class or of its nearest base that declares it.
    fn class_method(
        &mut self,
        class: Node,
        name: &str,
        is_static: bool,
        depth: usize,
    ) -> Option<Node> {
        let depth = depth.checked_sub(1)?;
        let own = class
            .members()
            .into_iter()
            .filter(|member| {
                member.kind() == SyntaxKind::MethodDeclaration
                    && member.modifier_flags().intersects(ModifierFlags::STATIC) == is_static
                    && member.name().kind() != SyntaxKind::ComputedPropertyName
                    && member.name().text() == name
            })
            .last();
        if own.is_some() {
            return own;
        }
        let base = class
            .heritage_clauses()
            .nodes()
            .into_iter()
            .find(|clause| clause.token() == SyntaxKind::ExtendsKeyword)?
            .types()
            .nodes()
            .into_iter()
            .next()?
            .expression();
        let base = self.origin(base, None, depth)?.value(class_like)?;
        self.class_method(base, name, is_static, depth)
    }

    /// The first argument of a standard function that returns it, such as
    /// `Object.defineProperty`, also through a variable.
    fn defined_object(&mut self, call: Node) -> Option<Node> {
        let mut callee = primitives::primitive_source(call.expression());
        if callee.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(callee);
            if symbol == 0 {
                return None;
            }
            let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
            if declaration.is_nil() || declaration.kind() != SyntaxKind::VariableDeclaration {
                return None;
            }
            callee = primitives::primitive_source(self.sole_value(declaration, symbol)?);
        }
        (callee.kind() == SyntaxKind::PropertyAccessExpression
            && matches!(
                callee.name().text(),
                "assign"
                    | "defineProperties"
                    | "defineProperty"
                    | "freeze"
                    | "preventExtensions"
                    | "seal"
                    | "setPrototypeOf"
            )
            && self.standard_object(callee.expression()))
        .then(|| call.arguments().into_iter().next())
        .flatten()
    }

    fn binding_origin(
        &mut self,
        identifier: Node,
        scope: Option<&Scope<'_>>,
        depth: usize,
    ) -> Option<Origin> {
        let symbol = self.symbol(identifier);
        if symbol == 0 {
            return None;
        }
        let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
        if declaration.is_nil() {
            return None;
        }
        match declaration.kind() {
            SyntaxKind::ClassDeclaration | SyntaxKind::FunctionDeclaration => {
                Some(Origin::Value(declaration))
            }
            SyntaxKind::Parameter => {
                let (argument, outer) = argument(symbol, scope)?;
                self.origin(argument, outer, depth)
            }
            SyntaxKind::VariableDeclaration => {
                let value = self.sole_value(declaration, symbol)?;
                self.origin(value, scope, depth)
            }
            SyntaxKind::BindingElement => {
                let variable = declaration.parent().parent();
                if declaration.parent().kind() != SyntaxKind::ObjectBindingPattern
                    || variable.kind() != SyntaxKind::VariableDeclaration
                    || !declaration.dot_dot_dot_token().is_nil()
                    || !declaration.initializer().is_nil()
                    || !self.binding_writes(declaration, symbol).is_empty()
                {
                    return None;
                }
                let name = declaration.property_name_or_name();
                if name.kind() == SyntaxKind::ComputedPropertyName {
                    return None;
                }
                let name = name.text().to_owned();
                self.property_origin(variable.initializer(), &name, scope, depth)
            }
            _ => None,
        }
    }

    /// The origin of `object.name`.
    fn property_origin(
        &mut self,
        object: Node,
        name: &str,
        scope: Option<&Scope<'_>>,
        depth: usize,
    ) -> Option<Origin> {
        let object = primitives::primitive_source(object);
        let depth = depth.checked_sub(1)?;
        if object.is_nil() {
            return None;
        }
        if let Some(module) = self.native_namespace(object) {
            return self
                .native_module_class(object, module, name)
                .map(Origin::Native);
        }
        match object.kind() {
            SyntaxKind::ObjectLiteralExpression => {
                self.origin(literal_member(object, name)?, scope, depth)
            }
            SyntaxKind::BinaryExpression
                if matches!(
                    object.operator_token().kind(),
                    SyntaxKind::CommaToken | SyntaxKind::EqualsToken
                ) =>
            {
                self.property_origin(object.right(), name, scope, depth)
            }
            SyntaxKind::ConditionalExpression => self
                .property_origin(object.when_true(), name, scope, depth)
                .or_else(|| self.property_origin(object.when_false(), name, scope, depth)),
            SyntaxKind::Identifier => {
                if let Some(value) = self.exported_member(object, name) {
                    return self.origin(value, scope, depth);
                }
                if let Some(call) = self.required_natively(object) {
                    return self.property_origin(call, name, scope, depth);
                }
                let symbol = self.symbol(object);
                if symbol == 0 {
                    return None;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if declaration.is_nil() {
                    return None;
                }
                match declaration.kind() {
                    SyntaxKind::Parameter => {
                        let (argument, outer) = argument(symbol, scope)?;
                        self.property_origin(argument, name, outer, depth)
                    }
                    SyntaxKind::VariableDeclaration => {
                        let value = self.sole_value(declaration, symbol)?;
                        self.property_origin(value, name, scope, depth)
                    }
                    _ => {
                        let literal = self.origin(object, scope, depth)?.value(object_literal)?;
                        self.property_origin(literal, name, scope, depth)
                    }
                }
            }
            SyntaxKind::PropertyAccessExpression => {
                let literal = self.origin(object, scope, depth)?.value(object_literal)?;
                self.property_origin(literal, name, scope, depth)
            }
            SyntaxKind::CallExpression => {
                if let Some(factory) = self.bundled_module_factory(object) {
                    return self.module_member(factory, name, depth);
                }
                if let Some(file) = self.commonjs_require_file(object) {
                    return self.file_member(file, name, depth);
                }
                if let Some((value, inner)) = self.call_result(object, scope, depth)
                    && let Some(origin) = self.property_origin(value, name, Some(&inner), depth)
                {
                    return Some(origin);
                }
                // A helper that copies the properties of an argument.
                object
                    .arguments()
                    .into_iter()
                    .find_map(|argument| self.property_origin(argument, name, scope, depth))
            }
            _ => None,
        }
    }

    /// The call of `var stream = require("stream")` that gives `name` its only
    /// value. The checker takes such a variable for an alias of the module.
    fn required_natively(&mut self, name: Node) -> Option<Node> {
        let local = self.checker.get_symbol_at_location(name, false);
        if local.0 == 0 {
            return None;
        }
        let [declaration] = self.checker.sym(local).declarations[..] else {
            return None;
        };
        if declaration.is_nil() || declaration.kind() != SyntaxKind::VariableDeclaration {
            return None;
        }
        let symbol = self.symbol(name);
        let value = self.sole_value(declaration, symbol)?;
        (value.kind() == SyntaxKind::CallExpression && self.native_namespace(value).is_some())
            .then_some(value)
    }

    /// A member that code writes to a binding: `exports.name = value`, or an
    /// entry of an export table, whose getters return the member.
    fn exported_member(&mut self, owner: Node, name: &str) -> Option<Node> {
        let symbol = self.symbol(owner);
        if symbol == 0 {
            return None;
        }
        let index = self.origin_index(owner);
        if let Some(members) = index
            .members
            .get(&(owner.text().to_owned(), name.to_owned()))
            && let Some((_, value)) = members
                .iter()
                .rev()
                .find(|(target, _)| self.symbol(*target) == symbol)
        {
            return Some(*value);
        }
        let tables = index.tables.get(owner.text())?;
        tables
            .iter()
            .filter(|(target, _)| self.symbol(*target) == symbol)
            .find_map(|(_, table)| literal_member(*table, name))
            .and_then(|value| {
                if function_like(value) && value.parameters().is_empty() {
                    returned_value(value)
                } else {
                    Some(value)
                }
            })
    }

    /// A member another module exports, copied by a call that receives the
    /// exports object: `__exportStar(require("./other"), exports)`.
    fn copied_member(
        &mut self,
        index: &FileIndex,
        owner: &str,
        accept: impl Fn(&mut Self, Node) -> bool,
        name: &str,
        depth: usize,
    ) -> Option<Origin> {
        let depth = depth.checked_sub(1)?;
        for (target, call) in index.copies.get(owner)? {
            if !accept(self, *target) {
                continue;
            }
            for argument in call.arguments() {
                if argument != *target
                    && argument.kind() != SyntaxKind::SpreadElement
                    && let Some(origin) = self.property_origin(argument, name, None, depth)
                {
                    return Some(origin);
                }
            }
        }
        None
    }

    /// The value that a required module assigns to `module.exports`.
    fn module_exports(&mut self, call: Node) -> Option<Node> {
        if let Some(factory) = self.bundled_module_factory(call) {
            let module = factory.parameters().into_iter().nth(1)?.name();
            return self.exported_member(module, "exports");
        }
        let file = self.commonjs_require_file(call)?;
        self.file_export(file, "module", "exports")
    }

    /// The last value a CommonJS file writes to `owner.name`.
    fn file_export(&mut self, file: Node, owner: &str, name: &str) -> Option<Node> {
        let index = self.origin_index(file);
        let members = index.members.get(&(owner.to_owned(), name.to_owned()))?;
        members
            .iter()
            .rev()
            .find(|(target, _)| commonjs::ambient(self.checker, *target))
            .map(|(_, value)| *value)
    }

    /// A member of the exports of a CommonJS file.
    fn file_member(&mut self, file: Node, name: &str, depth: usize) -> Option<Origin> {
        if let Some(value) = self.file_export(file, "exports", name) {
            return self.origin(value, None, depth);
        }
        if let Some(value) = self.file_export(file, "module", "exports") {
            return self.property_origin(value, name, None, depth);
        }
        let index = self.origin_index(file);
        self.copied_member(
            &index,
            "exports",
            |lowerer, target| commonjs::ambient(lowerer.checker, target),
            name,
            depth,
        )
    }

    /// A member of the module a bundler's factory function evaluates.
    fn module_member(&mut self, factory: Node, name: &str, depth: usize) -> Option<Origin> {
        let mut parameters = factory.parameters().into_iter();
        let exports = parameters.next()?.name();
        if let Some(value) = self.exported_member(exports, name) {
            return self.origin(value, None, depth);
        }
        if let Some(module) = parameters.next()
            && let Some(value) = self.exported_member(module.name(), "exports")
        {
            return self.property_origin(value, name, None, depth);
        }
        let symbol = self.symbol(exports);
        let index = self.origin_index(exports);
        self.copied_member(
            &index,
            exports.text(),
            |lowerer, target| lowerer.symbol(target) == symbol,
            name,
            depth,
        )
    }

    /// The class a constructor type creates.
    pub(super) fn constructed_class(&mut self, r#type: TypeId) -> Option<usize> {
        let signatures = self
            .checker
            .get_signatures_of_type(r#type, SignatureKind::CONSTRUCT);
        let mut identity = None;
        for signature in signatures {
            let result = self.checker.get_return_type_of_signature(signature);
            let symbol = self.checker.ty(result).symbol().0;
            let index = self.builtin_class(symbol)?;
            if identity.is_some_and(|existing| existing != index) {
                return None;
            }
            identity = Some(index);
        }
        identity
    }

    /// The class a JavaScript heritage expression evaluates to, as far as its
    /// origin shows. The definition compares it with the actual value.
    pub(super) fn origin_class(&mut self, expression: Node) -> Option<usize> {
        if let Some(parent) = self.mixin_base(expression) {
            return self.classes.definition_index_for_node(parent);
        }
        if !parameter_abi::is_javascript(expression) {
            return None;
        }
        if let Some(class) = self.origins.classes.get(&expression) {
            return *class;
        }
        let class = self.follow_class(expression, DEPTH);
        self.origins.classes.insert(expression, class);
        class
    }

    /// The constructor function a JavaScript heritage expression evaluates to,
    /// as far as its origin shows. The definition checks the actual value.
    pub(super) fn origin_function(&mut self, expression: Node) -> Option<Node> {
        if let Some(parent) = self.mixin_base(expression) {
            return constructor_function(parent).then_some(parent);
        }
        if !parameter_abi::is_javascript(expression) {
            return None;
        }
        if let Some(function) = self.origins.functions.get(&expression) {
            return *function;
        }
        let function = self
            .origin(expression, None, DEPTH)
            .and_then(|origin| origin.value(constructor_function));
        self.origins.functions.insert(expression, function);
        function
    }

    fn follow_class(&mut self, expression: Node, depth: usize) -> Option<usize> {
        let expression = primitives::primitive_source(expression);
        let depth = depth.checked_sub(1)?;
        if let Some(origin) = self.origin(expression, None, depth) {
            if let Origin::Native(class) = origin {
                return Some(class);
            }
            let class = origin.value(class_like)?;
            return self.classes.definition_index_for_node(class);
        }
        match expression.kind() {
            // The checker knows what the function returns, even when the
            // call goes through an untyped binding.
            SyntaxKind::CallExpression => {
                let (function, _) = self.callee(expression, None, depth)?;
                let r#type = self.checker.get_type_at_location(function);
                let signatures = self
                    .checker
                    .get_signatures_of_type(r#type, SignatureKind::CALL);
                let [signature] = signatures[..] else {
                    return None;
                };
                let result = self.checker.get_return_type_of_signature(signature);
                self.constructed_class(result)
            }
            SyntaxKind::Identifier => {
                let symbol = self.symbol(expression);
                if symbol == 0 {
                    return None;
                }
                let declaration = self.checker.sym(SymbolId(symbol)).value_declaration;
                if declaration.is_nil() || declaration.kind() != SyntaxKind::VariableDeclaration {
                    return None;
                }
                let value = self.sole_value(declaration, symbol)?;
                self.follow_class(value, depth)
            }
            _ => None,
        }
    }
}

fn argument<'a>(
    symbol: u32,
    scope: Option<&'a Scope<'a>>,
) -> Option<(Node, Option<&'a Scope<'a>>)> {
    let mut current = scope;
    while let Some(scope) = current {
        if let Some((_, argument)) = scope
            .arguments
            .iter()
            .find(|(parameter, _)| *parameter == symbol)
        {
            return Some((*argument, scope.outer));
        }
        current = scope.outer;
    }
    None
}
