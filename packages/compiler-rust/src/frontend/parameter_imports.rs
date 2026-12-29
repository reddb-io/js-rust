//! `import(name)` where `name` is a parameter of the enclosing named function
//! (an optional-dependency loader such as `requireOptional(packageName)`).
//! A native binary has no runtime module loader, so the specifier set is
//! closed at compile time: it is the string literals that every call site of
//! the function passes in that position. Each literal is then resolved
//! exactly like a literal `import("pkg")` relative to the importing file, so
//! the program observes the same package, rejection or builtin namespace that
//! Node would. Any other use of the function keeps the import refused.
use super::*;

/// One parameter-specifier import: the `import()` call, the function that
/// owns the parameter, and the parameter position.
#[derive(Clone, Copy)]
pub(crate) struct ParameterImport {
    pub call: Node,
    pub function: Node,
    pub index: usize,
    /// `const moduleName = 'undici'; import(moduleName)` (Recker's optional
    /// loaders): the specifier is a block-scoped constant bound to this
    /// package literal, so the literal set is exactly that one string.
    pub constant: Option<Node>,
}

/// The string literal bound by an unshadowed `const name = "pkg"` declared in
/// a block enclosing `call` (within its function), before the call. Builtin
/// specifiers keep their dedicated constant-namespace lowering.
fn constant_specifier(call: Node, name: &str) -> Option<Node> {
    let mut scope = call.parent();
    while !scope.is_nil() {
        if matches!(scope.kind(), SyntaxKind::Block | SyntaxKind::SourceFile) {
            for statement in scope.statements() {
                if statement.pos() >= call.pos() {
                    break;
                }
                if statement.kind() != SyntaxKind::VariableStatement {
                    continue;
                }
                let list = statement.declaration_list();
                for declaration in list.declarations().nodes() {
                    if declaration.name().kind() != SyntaxKind::Identifier
                        || declaration.name().text() != name
                    {
                        continue;
                    }
                    let literal = declaration.initializer();
                    if !list.flags().intersects(NodeFlags::CONST)
                        || !matches!(
                            literal.kind(),
                            SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
                        )
                        || builtins::module(literal.text()).is_some()
                    {
                        return None;
                    }
                    return Some(literal);
                }
            }
        }
        if matches!(
            scope.kind(),
            SyntaxKind::FunctionDeclaration
                | SyntaxKind::FunctionExpression
                | SyntaxKind::ArrowFunction
                | SyntaxKind::MethodDeclaration
                | SyntaxKind::Constructor
                | SyntaxKind::SourceFile
        ) {
            return None;
        }
        scope = scope.parent();
    }
    None
}

fn assigns(body: Node, name: &str) -> bool {
    let mut found = false;
    fn visit(node: Node, name: &str, found: &mut bool) {
        if *found {
            return;
        }
        if node.kind() == SyntaxKind::BinaryExpression
            && matches!(
                node.operator_token().kind(),
                SyntaxKind::EqualsToken
                    | SyntaxKind::PlusEqualsToken
                    | SyntaxKind::QuestionQuestionEqualsToken
                    | SyntaxKind::BarBarEqualsToken
                    | SyntaxKind::AmpersandAmpersandEqualsToken
            )
            && node.left().kind() == SyntaxKind::Identifier
            && node.left().text() == name
        {
            *found = true;
            return;
        }
        node.for_each_child(&mut |child| {
            visit(child, name, found);
            false
        });
    }
    visit(body, name, &mut found);
    found
}

/// Syntactic shape: the import's single argument is an unreassigned
/// parameter of the nearest enclosing named function declaration.
pub(crate) fn parameter_import(call: Node) -> Option<ParameterImport> {
    if call.kind() != SyntaxKind::CallExpression
        || call.expression().kind() != SyntaxKind::ImportKeyword
    {
        return None;
    }
    let args = call.arguments().into_iter().collect::<Vec<_>>();
    let [specifier] = args.as_slice() else {
        return None;
    };
    if specifier.kind() != SyntaxKind::Identifier {
        return None;
    }
    if let Some(literal) = constant_specifier(call, specifier.text()) {
        return Some(ParameterImport {
            call,
            function: Node::default(),
            index: 0,
            constant: Some(literal),
        });
    }
    let mut function = call.parent();
    while !function.is_nil()
        && !matches!(
            function.kind(),
            SyntaxKind::FunctionDeclaration
                | SyntaxKind::FunctionExpression
                | SyntaxKind::ArrowFunction
                | SyntaxKind::MethodDeclaration
                | SyntaxKind::Constructor
                | SyntaxKind::SourceFile
        )
    {
        function = function.parent();
    }
    if function.is_nil()
        || function.kind() != SyntaxKind::FunctionDeclaration
        || function.name().is_nil()
        || function.body().is_nil()
    {
        return None;
    }
    let name = specifier.text();
    let index = function.parameters().into_iter().position(|parameter| {
        parameter.name().kind() == SyntaxKind::Identifier
            && parameter.name().text() == name
            && parameter.dot_dot_dot_token().is_nil()
    })?;
    if assigns(function.body(), name) {
        return None;
    }
    Some(ParameterImport {
        call,
        function,
        index,
        constant: None,
    })
}

pub(crate) fn parameter_imports(file: Node) -> Vec<ParameterImport> {
    fn visit(node: Node, imports: &mut Vec<ParameterImport>) {
        if let Some(import) = parameter_import(node) {
            imports.push(import);
        }
        node.for_each_child(&mut |child| {
            visit(child, imports);
            false
        });
    }
    let mut imports = Vec::new();
    visit(file, &mut imports);
    imports
}

/// Every call of `function` in the program; any other reference to it (a
/// value use, an export alias that is itself used as a value) is rejected.
pub(crate) fn call_sites(
    checker: &mut Checker,
    files: &[Node],
    function: Node,
) -> Result<Vec<Node>, String> {
    let target = checker.get_symbol_at_location(function.name(), false);
    if target.0 == 0 {
        return Err("dynamic import specifier parameter has no function symbol".into());
    }
    let name = function.name().text().to_string();
    let mut identifiers = Vec::new();
    fn visit(node: Node, name: &str, identifiers: &mut Vec<Node>) {
        if node.kind() == SyntaxKind::Identifier && node.text() == name {
            identifiers.push(node);
        }
        node.for_each_child(&mut |child| {
            visit(child, name, identifiers);
            false
        });
    }
    for file in files {
        if is_declaration(&source_file_info(*file).file_name) {
            continue;
        }
        visit(*file, &name, &mut identifiers);
    }
    let mut calls = Vec::new();
    for identifier in identifiers {
        if identifier == function.name() {
            continue;
        }
        let parent = identifier.parent();
        // Import/export clauses only rename the binding; their uses are
        // checked where the local name is referenced.
        if matches!(
            parent.kind(),
            SyntaxKind::ImportSpecifier
                | SyntaxKind::ExportSpecifier
                | SyntaxKind::ImportClause
                | SyntaxKind::NamespaceImport
        ) {
            continue;
        }
        let mut symbol = checker.get_symbol_at_location(identifier, false);
        if symbol.0 == 0 {
            continue;
        }
        if checker.sym(symbol).flags.intersects(SymbolFlags::ALIAS) {
            symbol = checker.get_aliased_symbol(symbol);
        }
        if symbol != target {
            continue;
        }
        if parent.kind() != SyntaxKind::CallExpression || parent.expression() != identifier {
            return Err(format!(
                "dynamic import specifier comes from '{name}', which is used other than as a direct call"
            ));
        }
        calls.push(parent);
    }
    Ok(calls)
}

/// The parameter position of `identifier` when it names an unreassigned
/// parameter of a named function declaration.
fn parameter_of(checker: &mut Checker, identifier: Node) -> Option<(Node, usize)> {
    let symbol = checker.get_symbol_at_location(identifier, false);
    if symbol.0 == 0 {
        return None;
    }
    let declaration = checker.sym(symbol).value_declaration;
    if declaration.is_nil() || declaration.kind() != SyntaxKind::Parameter {
        return None;
    }
    let function = declaration.parent();
    if function.kind() != SyntaxKind::FunctionDeclaration
        || function.name().is_nil()
        || function.body().is_nil()
        || !declaration.dot_dot_dot_token().is_nil()
        || declaration.name().kind() != SyntaxKind::Identifier
    {
        return None;
    }
    let name = declaration.name().text().to_string();
    if assigns(function.body(), &name) {
        return None;
    }
    let index = function
        .parameters()
        .into_iter()
        .position(|parameter| parameter == declaration)?;
    Some((function, index))
}

const MAX_SOURCE_DEPTH: usize = 8;

/// String literals that can flow into `value`.
fn value_literals(
    checker: &mut Checker,
    files: &[Node],
    value: Node,
    depth: usize,
) -> Result<Vec<Node>, String> {
    if depth > MAX_SOURCE_DEPTH {
        return Err("dynamic import specifier flows through too many calls".into());
    }
    let mut value = value;
    while matches!(
        value.kind(),
        SyntaxKind::ParenthesizedExpression
            | SyntaxKind::AsExpression
            | SyntaxKind::NonNullExpression
    ) {
        value = value.expression();
    }
    if matches!(
        value.kind(),
        SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
    ) {
        return Ok(vec![value]);
    }
    if value.kind() != SyntaxKind::Identifier {
        return Err(
            "dynamic import specifier is not a string literal or a forwarded parameter".into(),
        );
    }
    if let Some((function, index)) = parameter_of(checker, value) {
        return parameter_literals(checker, files, function, index, depth + 1);
    }
    // `for (const name of names)` where `names` is a forwarded array.
    let symbol = checker.get_symbol_at_location(value, false);
    let declaration = if symbol.0 == 0 {
        Node::NIL
    } else {
        checker.sym(symbol).value_declaration
    };
    if !declaration.is_nil()
        && declaration.kind() == SyntaxKind::VariableDeclaration
        && declaration.name().kind() == SyntaxKind::Identifier
        && declaration.parent().parent().kind() == SyntaxKind::ForOfStatement
        && declaration.parent().flags().intersects(NodeFlags::CONST)
    {
        let iterable = declaration.parent().parent().expression();
        return element_literals(checker, files, iterable, depth + 1);
    }
    Err("dynamic import specifier is not a string literal or a forwarded parameter".into())
}

/// String literals that can be elements of the array `value`.
fn element_literals(
    checker: &mut Checker,
    files: &[Node],
    value: Node,
    depth: usize,
) -> Result<Vec<Node>, String> {
    if depth > MAX_SOURCE_DEPTH {
        return Err("dynamic import specifier flows through too many calls".into());
    }
    let mut value = value;
    while matches!(
        value.kind(),
        SyntaxKind::ParenthesizedExpression
            | SyntaxKind::AsExpression
            | SyntaxKind::NonNullExpression
    ) {
        value = value.expression();
    }
    if value.kind() == SyntaxKind::ArrayLiteralExpression {
        let mut literals = Vec::new();
        for element in value.elements() {
            if element.kind() == SyntaxKind::SpreadElement {
                return Err("dynamic import specifier array has a spread element".into());
            }
            literals.extend(value_literals(checker, files, element, depth + 1)?);
        }
        return Ok(literals);
    }
    if value.kind() == SyntaxKind::Identifier
        && let Some((function, index)) = parameter_of(checker, value)
    {
        let mut literals = Vec::new();
        for call in call_sites(checker, files, function)? {
            let Some(argument) = call.arguments().into_iter().nth(index) else {
                return Err("dynamic import specifier array argument is missing at a call".into());
            };
            literals.extend(element_literals(checker, files, argument, depth + 1)?);
        }
        return Ok(literals);
    }
    Err("dynamic import specifier array is not a literal or a forwarded parameter".into())
}

fn parameter_literals(
    checker: &mut Checker,
    files: &[Node],
    function: Node,
    index: usize,
    depth: usize,
) -> Result<Vec<Node>, String> {
    let name = function.name().text().to_string();
    let mut literals = Vec::new();
    for call in call_sites(checker, files, function)? {
        let Some(argument) = call.arguments().into_iter().nth(index) else {
            return Err(format!(
                "dynamic import specifier comes from a '{name}' call without that argument"
            ));
        };
        literals.extend(
            value_literals(checker, files, argument, depth)
                .map_err(|reason| format!("{reason} (at a '{name}' call)"))?,
        );
    }
    Ok(literals)
}

/// The exact literal set for an import specifier parameter. Uncalled
/// forwarding functions contribute nothing.
pub(crate) fn checked_literals(
    checker: &mut Checker,
    files: &[Node],
    import: &ParameterImport,
) -> Result<Vec<Node>, String> {
    if let Some(literal) = import.constant {
        return Ok(vec![literal]);
    }
    let literals = parameter_literals(checker, files, import.function, import.index, 0)?;
    if literals.is_empty() {
        let name = import.function.name().text();
        return Err(format!(
            "dynamic import specifier parameter of '{name}' has no literal call sites"
        ));
    }
    Ok(literals)
}

fn is_exports(node: Node) -> bool {
    (node.kind() == SyntaxKind::Identifier && node.text() == "exports") || is_module_exports(node)
}

fn is_module_exports(node: Node) -> bool {
    node.kind() == SyntaxKind::PropertyAccessExpression
        && node.name().text() == "exports"
        && node.expression().kind() == SyntaxKind::Identifier
        && node.expression().text() == "module"
}

fn string_name(node: Node) -> Option<String> {
    matches!(
        node.kind(),
        SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
    )
    .then(|| node.text().to_string())
}

/// The named exports Node's cjs-module-lexer detects in a CommonJS source,
/// which become the import() namespace's names beside `default`:
/// `exports.x =`, `module.exports.x =`, `exports["x"] =`,
/// `Object.defineProperty(exports, "x", ...)`, and the leading identifier or
/// member-valued properties of `module.exports = { a, b: c }` (the lexer
/// stops at the first other value). Re-exports through `require()` are not
/// followed.
pub(crate) fn commonjs_export_names(file: Node) -> Vec<String> {
    fn visit(node: Node, names: &mut Vec<String>) {
        if node.kind() == SyntaxKind::BinaryExpression
            && node.operator_token().kind() == SyntaxKind::EqualsToken
        {
            let left = node.left();
            if left.kind() == SyntaxKind::PropertyAccessExpression && is_exports(left.expression())
            {
                names.push(left.name().text().to_string());
            } else if left.kind() == SyntaxKind::ElementAccessExpression
                && is_exports(left.expression())
                && let Some(name) = string_name(left.argument_expression())
            {
                names.push(name);
            } else if is_module_exports(left)
                && node.right().kind() == SyntaxKind::ObjectLiteralExpression
            {
                for property in node.right().properties() {
                    match property.kind() {
                        SyntaxKind::ShorthandPropertyAssignment => {
                            names.push(property.name().text().to_string());
                        }
                        SyntaxKind::PropertyAssignment
                            if matches!(
                                property.initializer().kind(),
                                SyntaxKind::Identifier | SyntaxKind::PropertyAccessExpression
                            ) =>
                        {
                            let name = property.name();
                            let Some(name) = (name.kind() == SyntaxKind::Identifier)
                                .then(|| name.text().to_string())
                                .or_else(|| string_name(name))
                            else {
                                break;
                            };
                            names.push(name);
                        }
                        _ => break,
                    }
                }
            }
        }
        if node.kind() == SyntaxKind::CallExpression
            && node.expression().kind() == SyntaxKind::PropertyAccessExpression
            && node.expression().name().text() == "defineProperty"
            && node.expression().expression().kind() == SyntaxKind::Identifier
            && node.expression().expression().text() == "Object"
        {
            let args = node.arguments().into_iter().collect::<Vec<_>>();
            if let [target, name, ..] = args.as_slice()
                && is_exports(*target)
                && let Some(name) = string_name(*name)
            {
                names.push(name);
            }
        }
        node.for_each_child(&mut |child| {
            visit(child, names);
            false
        });
    }
    let mut names = Vec::new();
    visit(file, &mut names);
    names.retain(|name| name != "default");
    names.sort();
    names.dedup();
    names
}
