//! JavaScript declarations whose later values contradict their inferred type.
//!
//! `let port = 80; port = String(port);` is ordinary JavaScript, yet the
//! checker keeps calling `port` a number: the declaration alone decides the
//! type, and every later read, call result and derived binding repeats it. A
//! native cell built from that type cannot hold the values the program
//! stores. Such a variable, parameter or property has no static type, so the
//! checker is told so before lowering asks it anything.
//!
//! A variable that is only ever cleared (`current = null`), or whose `var`
//! may be read before it ran, keeps its type and gains the missing value.
//!
//! An object literal that later loses one of its properties (`delete env[key]`)
//! has no closed set of properties, so it has no static type either.
//!
//! A function whose documentation names one result (`@return {Promise}` above
//! a getter that returns a function) while its body returns another has no
//! static result type. Neither has a method or getter that a subclass overrides
//! with another result: a call through the base receives either.
//!
//! What takes over an element that may be missing (`const value = parts[1]`)
//! has no static type where the program looks for that; see `missing_reads`.
//!
//! An array whose first elements decided its type (`parts = ["{"]`) and that
//! later stores something else (`parts.push(nested)`) has elements of any type.

use std::collections::{HashMap, HashSet};

use source_frontend::{
    checker::Checker,
    flags::{ModifierFlags, TypeFlags},
    prelude::{Node, SignatureKind, SymbolId, SyntaxKind, TypeId},
    program,
};

use super::{
    Lowerer, hoisted_reads, local_storage::local_assignment_operator, missing_reads,
    parameter_abi, parameter_defaults, primitives, receivers, replaced_members, updates,
};

/// A variable or property and the assignment that stores into it. Patterns and
/// loop heads store without an expression of their own.
struct Write {
    target: Node,
    assignment: Option<Node>,
}

/// `array.push(value)`, `array.unshift(...values)` or `array[i] = value`.
struct Store {
    array: Write,
    value: Node,
}

#[derive(Default)]
struct Writes {
    assigned: Vec<Write>,
    stored: Vec<Store>,
    /// The member expressions of `delete` operators.
    deleted: Vec<Node>,
    /// Functions with a documented result.
    documented: Vec<Node>,
    /// Classes that extend another one.
    derived: Vec<Node>,
    /// Assigned members of what may be a builtin object.
    members: Vec<Node>,
    /// Elements that an expression reads.
    elements: Vec<Node>,
    /// Parameters typed by their default value.
    defaulted: Vec<Node>,
}

/// The expression after `extends`.
fn heritage(class: Node) -> Option<Node> {
    class
        .heritage_clauses()
        .nodes()
        .into_iter()
        .find(|clause| clause.token() == SyntaxKind::ExtendsKeyword)
        .and_then(|clause| clause.types().nodes().into_iter().next())
        .map(|base| base.expression())
}

/// The JavaScript class that `class` extends, where the checker knows it.
fn base_class(checker: &mut Checker, class: Node) -> Option<Node> {
    let constructor = checker.get_type_at_location(heritage(class)?);
    let symbol = checker.ty(constructor).symbol();
    if symbol.0 == 0 {
        return None;
    }
    let declaration = checker.sym(symbol).value_declaration;
    (!declaration.is_nil()
        && matches!(
            declaration.kind(),
            SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
        )
        && parameter_abi::is_javascript(declaration))
    .then_some(declaration)
}

/// The methods and getters of the classes `class` extends whose result its
/// own overrides do not share.
fn overridden(checker: &mut Checker, class: Node, found: &mut Vec<Node>) {
    let instance_members = |class: Node| {
        class
            .members()
            .into_iter()
            .filter(|member| {
                matches!(
                    member.kind(),
                    SyntaxKind::MethodDeclaration | SyntaxKind::GetAccessor
                ) && !member.modifier_flags().intersects(ModifierFlags::STATIC)
                    && member.name().kind() == SyntaxKind::Identifier
                    && !member.body().is_nil()
                    && member.asterisk_token().is_nil()
            })
            .collect::<Vec<_>>()
    };
    let result = |checker: &mut Checker, member: Node| {
        let signature = checker.get_signature_from_declaration(member);
        checker.get_return_type_of_signature(signature)
    };
    let members = instance_members(class);
    let mut visited = vec![class];
    while let Some(base) = base_class(checker, visited[visited.len() - 1]) {
        if visited.contains(&base) {
            break;
        }
        visited.push(base);
        for original in instance_members(base) {
            let Some(member) = members.iter().copied().find(|member| {
                member.kind() == original.kind() && member.name().text() == original.name().text()
            }) else {
                continue;
            };
            let shared = result(checker, original);
            if checker
                .ty(shared)
                .flags
                .intersects(TypeFlags::ANY | TypeFlags::VOID)
            {
                continue;
            }
            let own = result(checker, member);
            if checker.ty(own).flags.intersects(TypeFlags::ANY)
                || contradicts(checker, own, shared)
            {
                found.push(original);
            }
        }
    }
}

/// Whether a comment alone declares what `node` returns.
fn documents_result(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::FunctionDeclaration
            | SyntaxKind::FunctionExpression
            | SyntaxKind::ArrowFunction
            | SyntaxKind::MethodDeclaration
            | SyntaxKind::GetAccessor
    ) && !node.type_().is_nil()
        && node.type_().kind() != SyntaxKind::TypePredicate
        && !node.body().is_nil()
        && node.asterisk_token().is_nil()
        && !node.modifier_flags().intersects(ModifierFlags::ASYNC)
}

/// Whether the body of `function` returns something its documentation does
/// not describe.
fn misdocumented(checker: &mut Checker, function: Node) -> bool {
    let mut returned = Vec::new();
    if function.body().kind() == SyntaxKind::Block {
        parameter_abi::collect_returns(function.body(), &mut returned);
    } else {
        returned.push(function.body());
    }
    let signature = checker.get_signature_from_declaration(function);
    let declared = checker.get_return_type_of_signature(signature);
    if checker.ty(declared).flags.intersects(TypeFlags::ANY) {
        return false;
    }
    returned.into_iter().any(|value| {
        !value.is_nil() && {
            // Nothing but the comment vouches for a value of type `any`.
            let value = checker.get_type_at_location(value);
            checker.ty(value).flags.intersects(TypeFlags::ANY)
                || contradicts(checker, value, declared)
        }
    })
}

fn stored(node: Node, found: &mut Vec<Store>) {
    let (array, values) = if node.kind() == SyntaxKind::CallExpression {
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression
            || !matches!(member.name().text(), "push" | "unshift")
        {
            return;
        }
        (member.expression(), node.arguments().into_iter().collect())
    } else if node.kind() == SyntaxKind::BinaryExpression
        && node.operator_token().kind() == SyntaxKind::EqualsToken
        && node.left().kind() == SyntaxKind::ElementAccessExpression
    {
        (node.left().expression(), vec![node.right()])
    } else {
        return;
    };
    let array = primitives::primitive_source(array);
    if matches!(
        array.kind(),
        SyntaxKind::Identifier | SyntaxKind::PropertyAccessExpression
    ) {
        found.extend(values.into_iter().map(|value| Store {
            array: Write {
                target: array,
                assignment: None,
            },
            value,
        }));
    }
}

fn pattern_writes(node: Node, found: &mut Vec<Write>) {
    let node = primitives::primitive_source(node);
    match node.kind() {
        SyntaxKind::Identifier | SyntaxKind::PropertyAccessExpression => found.push(Write {
            target: node,
            assignment: None,
        }),
        SyntaxKind::BinaryExpression => pattern_writes(node.left(), found),
        SyntaxKind::SpreadElement => pattern_writes(node.expression(), found),
        SyntaxKind::ArrayLiteralExpression => {
            for element in node.elements() {
                pattern_writes(element, found);
            }
        }
        SyntaxKind::ObjectLiteralExpression => {
            for property in node.properties() {
                match property.kind() {
                    SyntaxKind::ShorthandPropertyAssignment => {
                        pattern_writes(property.name(), found);
                    }
                    SyntaxKind::PropertyAssignment => {
                        pattern_writes(property.initializer(), found);
                    }
                    SyntaxKind::SpreadAssignment => pattern_writes(property.expression(), found),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn writes(node: Node, all: &mut Writes) {
    stored(node, &mut all.stored);
    if node.kind() == SyntaxKind::DeleteExpression {
        let member = primitives::primitive_source(node.expression());
        if matches!(
            member.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) {
            all.deleted.push(member);
        }
    }
    if missing_reads::candidate(node) {
        all.elements.push(node);
    }
    if parameter_defaults::candidate(node) {
        all.defaulted.push(node);
    }
    if documents_result(node) {
        all.documented.push(node);
    }
    if matches!(
        node.kind(),
        SyntaxKind::ClassDeclaration | SyntaxKind::ClassExpression
    ) && heritage(node).is_some()
    {
        all.derived.push(node);
    }
    let found = &mut all.assigned;
    if node.kind() == SyntaxKind::BinaryExpression
        && local_assignment_operator(node.operator_token().kind())
    {
        let target = primitives::primitive_source(node.left());
        if replaced_members::candidate(target) {
            all.members.push(target);
        }
        if matches!(
            target.kind(),
            SyntaxKind::Identifier | SyntaxKind::PropertyAccessExpression
        ) {
            found.push(Write {
                target,
                assignment: Some(node),
            });
        } else {
            pattern_writes(target, found);
        }
    } else if matches!(
        node.kind(),
        SyntaxKind::ForOfStatement | SyntaxKind::ForInStatement
    ) && node.initializer().kind() != SyntaxKind::VariableDeclarationList
    {
        pattern_writes(node.initializer(), found);
    }
    node.for_each_child(&mut |child| {
        writes(child, all);
        false
    });
}

/// Whether `member` names a property that the object literal the variable
/// started with has, or may have.
fn loses_property(checker: &Checker, member: Node, symbol: SymbolId) -> bool {
    let declaration = checker.sym(symbol).value_declaration;
    if declaration.kind() != SyntaxKind::VariableDeclaration || declaration.initializer().is_nil() {
        return false;
    }
    let literal = primitives::primitive_source(declaration.initializer());
    if literal.kind() != SyntaxKind::ObjectLiteralExpression {
        return false;
    }
    let key = if member.kind() == SyntaxKind::PropertyAccessExpression {
        Some(member.name())
    } else {
        Some(primitives::primitive_source(member.argument_expression())).filter(|key| {
            matches!(
                key.kind(),
                SyntaxKind::StringLiteral
                    | SyntaxKind::NumericLiteral
                    | SyntaxKind::NoSubstitutionTemplateLiteral
            )
        })
    };
    literal.properties().into_iter().any(|property| {
        let name = property.name();
        key.is_none_or(|key| {
            name.is_nil()
                || name.kind() == SyntaxKind::ComputedPropertyName
                || name.text() == key.text()
        })
    })
}

fn written(checker: &mut Checker, write: &Write) -> SymbolId {
    let target = write.target;
    if target.kind() != SyntaxKind::Identifier {
        return checker.get_symbol_at_location(target.name(), false);
    }
    if target.parent().kind() == SyntaxKind::ShorthandPropertyAssignment {
        return checker.get_shorthand_assignment_value_symbol(target.parent());
    }
    checker.get_symbol_at_location(target, false)
}

fn contradicted(checker: &mut Checker, write: &Write, symbol: SymbolId) -> bool {
    let declared = checker.get_type_of_symbol(symbol);
    let Some(assignment) = write.assignment else {
        // No planner follows these values into the cell of the variable.
        let assigned = checker.get_assigned_type(write.target);
        return checker.ty(declared).flags.intersects(TypeFlags::ANY)
            || checker.ty(assigned).flags.intersects(TypeFlags::ANY)
            || contradicts(checker, assigned, declared);
    };
    // The slot of a pattern element follows its source alone.
    if checker.ty(declared).flags.intersects(TypeFlags::ANY)
        && checker.sym(symbol).value_declaration.kind() == SyntaxKind::BindingElement
    {
        return true;
    }
    let compound = updates::compound_operator(assignment.operator_token().kind()).is_some();
    let assigned = checker.get_type_at_location(if compound {
        assignment
    } else {
        assignment.right()
    });
    if !compound
        && checker.ty(assigned).flags.intersects(TypeFlags::ANY)
        && !checker.ty(declared).flags.intersects(TypeFlags::ANY)
        && unknowable(checker, assignment.right())
    {
        return true;
    }
    contradicts(checker, assigned, declared)
}

/// Whether the value of `node` comes from a library function that promises
/// nothing about its result (`JSON.parse(text)`, `Object.create(base)`). The
/// `any` of a JavaScript function may still turn out to be one native type.
fn unknowable(checker: &mut Checker, node: Node) -> bool {
    let node = primitives::primitive_source(node);
    match node.kind() {
        SyntaxKind::CallExpression => {
            let signature = checker.get_resolved_signature_exported(node);
            if signature.0 != 0 {
                let declaration = checker.sig(signature).declaration;
                if !declaration.is_nil() && !parameter_abi::is_javascript(declaration) {
                    return promises_nothing(declaration.type_());
                }
            }
            unknowable(checker, node.expression())
        }
        SyntaxKind::PropertyAccessExpression
        | SyntaxKind::ElementAccessExpression
        | SyntaxKind::AwaitExpression => unknowable(checker, node.expression()),
        SyntaxKind::ConditionalExpression => {
            unknowable(checker, node.when_true()) || unknowable(checker, node.when_false())
        }
        SyntaxKind::BinaryExpression => {
            matches!(
                node.operator_token().kind(),
                SyntaxKind::BarBarToken
                    | SyntaxKind::AmpersandAmpersandToken
                    | SyntaxKind::QuestionQuestionToken
            ) && (unknowable(checker, node.left()) || unknowable(checker, node.right()))
        }
        _ => false,
    }
}

/// `any` or `Promise<any>`.
fn promises_nothing(ty: Node) -> bool {
    !ty.is_nil()
        && (ty.kind() == SyntaxKind::AnyKeyword
            || ty.kind() == SyntaxKind::TypeReference
                && ty.type_arguments().into_iter().any(promises_nothing))
}

/// Whether JavaScript source alone inferred the type of `symbol`.
fn inferred(checker: &Checker, symbol: SymbolId) -> bool {
    if symbol.0 == 0 {
        return false;
    }
    let declaration = checker.sym(symbol).value_declaration;
    if declaration.is_nil() || !parameter_abi::is_javascript(declaration) {
        return false;
    }
    match declaration.kind() {
        SyntaxKind::VariableDeclaration
        | SyntaxKind::Parameter
        | SyntaxKind::PropertyDeclaration
        | SyntaxKind::PropertyAssignment => declaration.type_().is_nil(),
        SyntaxKind::BindingElement | SyntaxKind::ShorthandPropertyAssignment => true,
        // `this.size = 1` in a constructor declares the property.
        SyntaxKind::BinaryExpression => {
            let left = declaration.left();
            left.kind() == SyntaxKind::PropertyAccessExpression
                && left.expression().kind() == SyntaxKind::ThisKeyword
        }
        _ => false,
    }
}

/// Whether a value of type `assigned` has no place in the declared type.
/// Null and undefined always do: the cells of JavaScript variables keep them.
fn contradicts(checker: &mut Checker, assigned: TypeId, declared: TypeId) -> bool {
    let open = TypeFlags::ANY | TypeFlags::UNKNOWN | TypeFlags::NEVER;
    if checker.ty(declared).flags.intersects(open) || checker.ty(assigned).flags.intersects(open) {
        return false;
    }
    let assigned = checker.get_non_nullable_type(assigned);
    if checker.ty(assigned).flags.intersects(open)
        || checker.is_type_assignable_to(assigned, declared)
    {
        return false;
    }
    // Callbacks of different arity share one represented call.
    let callable = |checker: &mut Checker, ty| {
        !checker
            .get_signatures_of_type(ty, SignatureKind::CALL)
            .is_empty()
    };
    !(callable(checker, assigned) && callable(checker, declared))
}

/// Whether a variable without a declared type (`var parts; parts = ["{"]`)
/// has the type of its last assignment where an array operation contradicts it.
fn evolved(checker: &mut Checker, store: &Store, symbol: SymbolId) -> bool {
    let declaration = checker.sym(symbol).value_declaration;
    let declared = checker.get_type_of_symbol(symbol);
    if store.array.target.kind() != SyntaxKind::Identifier
        || declaration.kind() != SyntaxKind::VariableDeclaration
        || !declaration.initializer().is_nil()
        || !checker.ty(declared).flags.intersects(TypeFlags::ANY)
    {
        return false;
    }
    let current = checker.get_type_at_location(store.array.target);
    refilled_as(checker, store, current)
}

/// Whether an array holds elements that its first ones did not announce.
fn refilled(checker: &mut Checker, store: &Store, symbol: SymbolId) -> bool {
    let declared = checker.get_type_of_symbol(symbol);
    refilled_as(checker, store, declared)
}

fn refilled_as(checker: &mut Checker, store: &Store, declared: TypeId) -> bool {
    if checker.ty(declared).flags.intersects(TypeFlags::ANY) {
        return false;
    }
    let declared = checker.get_non_nullable_type(declared);
    if !checker.is_array_type(declared) {
        return false;
    }
    let element = checker.get_element_type_of_array_type(declared);
    let open = TypeFlags::ANY | TypeFlags::UNKNOWN | TypeFlags::NEVER;
    if element == TypeId::NIL || checker.ty(element).flags.intersects(open) {
        return false;
    }
    let mut value = store.value;
    let spread = value.kind() == SyntaxKind::SpreadElement;
    if spread {
        value = value.expression();
    }
    let mut assigned = checker.get_type_at_location(value);
    if spread && !checker.ty(assigned).flags.intersects(TypeFlags::ANY) {
        if !checker.is_array_type(assigned) {
            return true;
        }
        assigned = checker.get_element_type_of_array_type(assigned);
    }
    if assigned == TypeId::NIL || checker.ty(assigned).flags.intersects(TypeFlags::NEVER) {
        return false;
    }
    checker
        .ty(assigned)
        .flags
        .intersects(TypeFlags::ANY | TypeFlags::UNKNOWN)
        || !checker.is_type_assignable_to(assigned, element)
}

/// The null and undefined that `write` stores and the declared type lacks.
fn cleared(checker: &mut Checker, write: &Write, symbol: SymbolId) -> TypeFlags {
    let nullish = TypeFlags::NULL | TypeFlags::UNDEFINED;
    let open = TypeFlags::ANY | TypeFlags::UNKNOWN | TypeFlags::NEVER;
    let present = |checker: &Checker, ty: TypeId| {
        let ty = checker.ty(ty);
        if ty.flags.intersects(TypeFlags::UNION) {
            ty.types()
                .iter()
                .fold(TypeFlags::NONE, |flags, arm| {
                    flags | (checker.ty(*arm).flags & nullish)
                })
        } else {
            ty.flags & nullish
        }
    };
    if !checker.strict_null_checks {
        return TypeFlags::NONE;
    }
    let assigned = match write.assignment {
        None => checker.get_assigned_type(write.target),
        Some(node) if updates::compound_operator(node.operator_token().kind()).is_some() => {
            return TypeFlags::NONE;
        }
        Some(node) => checker.get_type_at_location(node.right()),
    };
    let declared = checker.get_type_of_symbol(symbol);
    if checker.ty(declared).flags.intersects(open) {
        return TypeFlags::NONE;
    }
    present(checker, assigned) & !present(checker, declared)
}

/// Whether the declaration of `symbol` settles its type without asking about
/// other variables.
fn self_contained(checker: &Checker, symbol: SymbolId) -> bool {
    let declaration = checker.sym(symbol).value_declaration;
    if !matches!(
        declaration.kind(),
        SyntaxKind::VariableDeclaration | SyntaxKind::Parameter
    ) {
        return false;
    }
    let initializer = declaration.initializer();
    initializer.is_nil()
        || matches!(
            primitives::primitive_source(initializer).kind(),
            SyntaxKind::StringLiteral
                | SyntaxKind::NumericLiteral
                | SyntaxKind::TrueKeyword
                | SyntaxKind::FalseKeyword
                | SyntaxKind::NoSubstitutionTemplateLiteral
                | SyntaxKind::TemplateExpression
                | SyntaxKind::RegularExpressionLiteral
                | SyntaxKind::NewExpression
        )
}

/// JavaScript declarations whose type the checker had wrong.
#[derive(Default)]
pub(super) struct Reassigned {
    /// Those that have no static type.
    pub(super) opened: HashSet<Node>,
    /// Those that keep their type and may also be null or undefined.
    pub(super) cleared: HashMap<Node, TypeFlags>,
    /// Arrays whose elements have no static type.
    pub(super) refilled: HashSet<Node>,
    /// Assigned members of what may be a builtin object.
    pub(super) members: Vec<Node>,
    /// Element reads that may find nothing.
    pub(super) missing: HashSet<Node>,
}

/// Clears that a function makes behind the back of the one that declares and
/// reads the variable. Control flow analysis keeps the type of the last
/// assignment across the call.
fn cleared_elsewhere(checker: &mut Checker, clears: &[(Write, TypeFlags)]) -> Vec<bool> {
    let mut watched = HashMap::new();
    let keys = clears
        .iter()
        .map(|(write, _)| {
            if write.target.kind() != SyntaxKind::Identifier {
                return None;
            }
            let symbol = written(checker, write);
            let declaration = checker.sym(symbol).value_declaration;
            let owner = hoisted_reads::owner(declaration);
            if owner == hoisted_reads::owner(write.target) {
                return None;
            }
            let key = (owner, write.target.text().to_string());
            watched.insert(key.clone(), declaration.end());
            Some(key)
        })
        .collect::<Vec<_>>();
    let mut read = HashSet::new();
    if !watched.is_empty() {
        for file in program::source_files() {
            if parameter_abi::is_javascript(file) {
                hoisted_reads::own_reads(file, &watched, &mut read);
            }
        }
    }
    keys.into_iter()
        .map(|key| key.is_some_and(|key| read.contains(&key)))
        .collect()
}

/// Give every contradicted JavaScript declaration of the program type `any`.
/// Declarations that are only cleared become nullable.
///
/// The comparison needs the types it is about to replace, and the checker
/// caches what it derives from them: a new one takes its place.
pub(super) fn open(checker: &mut Checker) -> Reassigned {
    open_files(checker, program::source_files())
}

/// `open` for the JavaScript among `files` alone.
pub(super) fn open_files(
    checker: &mut Checker,
    files: impl IntoIterator<Item = Node>,
) -> Reassigned {
    let mut candidates = Writes::default();
    let mut unassigned = Vec::new();
    let mut javascript = Vec::new();
    for file in files {
        if parameter_abi::is_javascript(file) {
            javascript.push(file);
            writes(file, &mut candidates);
            hoisted_reads::unassigned_vars(file, &mut unassigned);
        }
    }
    let mut contradictions = Vec::new();
    for member in candidates.deleted {
        let target = primitives::primitive_source(member.expression());
        if target.kind() != SyntaxKind::Identifier {
            continue;
        }
        let write = Write {
            target,
            assignment: None,
        };
        let symbol = written(checker, &write);
        if inferred(checker, symbol) && loses_property(checker, member, symbol) {
            contradictions.push(write);
        }
    }
    let mut clears = Vec::new();
    let mut stores = Vec::new();
    for store in candidates.stored {
        let symbol = written(checker, &store.array);
        if !inferred(checker, symbol) {
            continue;
        }
        if refilled(checker, &store, symbol) {
            stores.push(store.array);
        } else if evolved(checker, &store, symbol) {
            contradictions.push(store.array);
        }
    }
    for write in candidates.assigned {
        let symbol = written(checker, &write);
        if !inferred(checker, symbol) {
            continue;
        }
        if contradicted(checker, &write, symbol) {
            contradictions.push(write);
        } else {
            let missing = cleared(checker, &write, symbol);
            if !missing.is_empty() {
                clears.push((write, missing));
            }
        }
    }
    if checker.strict_null_checks {
        for name in unassigned {
            let symbol = checker.get_symbol_at_location(name, false);
            if inferred(checker, symbol) {
                clears.push((
                    Write {
                        target: name,
                        assignment: None,
                    },
                    TypeFlags::UNDEFINED,
                ));
            }
        }
    }
    let mut open_results = Vec::new();
    for function in candidates.documented {
        if misdocumented(checker, function) {
            open_results.push(function);
        }
    }
    for class in candidates.derived {
        overridden(checker, class, &mut open_results);
    }
    let mut patterns = Vec::new();
    for parameter in parameter_defaults::open(checker, candidates.defaulted, &javascript) {
        if parameter.kind() == SyntaxKind::BindingElement {
            patterns.push(parameter_defaults::parameter(parameter));
        }
        contradictions.push(Write {
            target: parameter.name(),
            assignment: None,
        });
    }
    let mut missing = HashSet::new();
    for read in candidates.elements {
        let Some(taker) = missing_reads::taker(checker, read) else {
            continue;
        };
        let write = match taker {
            missing_reads::Taker::Expression => None,
            missing_reads::Taker::Function(function) => {
                open_results.push(function);
                None
            }
            missing_reads::Taker::Declaration(declaration) => Some(Write {
                target: declaration.name(),
                assignment: None,
            }),
            missing_reads::Taker::Assignment(assignment) => Some(Write {
                target: primitives::primitive_source(assignment.left()),
                assignment: Some(assignment),
            }),
        };
        if let Some(write) = write {
            let symbol = written(checker, &write);
            if !inferred(checker, symbol) {
                continue;
            }
            contradictions.push(write);
        }
        missing.insert(read);
    }
    if contradictions.is_empty()
        && clears.is_empty()
        && stores.is_empty()
        && open_results.is_empty()
    {
        return Reassigned {
            members: candidates.members,
            missing,
            ..Default::default()
        };
    }
    let elsewhere = cleared_elsewhere(checker, &clears);
    let clears = clears
        .into_iter()
        .zip(elsewhere)
        .filter_map(|(clear, elsewhere)| {
            if elsewhere {
                contradictions.push(clear.0);
                None
            } else {
                Some(clear)
            }
        })
        .collect::<Vec<_>>();
    *checker = Checker::new(checker.id as usize - 1);
    let any = checker.any_type;
    let any_promise = checker.create_promise_type(any);
    for function in open_results {
        // Asking what a callback is called with would resolve the call that
        // takes it, with the result type that is about to be replaced.
        let argument = is_argument(function);
        if argument {
            checker.push_contextual_type(function, any, false);
        }
        let signature = checker.get_signature_from_declaration(function);
        if argument {
            checker.pop_contextual_type();
        }
        let result = if function.modifier_flags().intersects(ModifierFlags::ASYNC) {
            any_promise
        } else {
            any
        };
        checker.sig_mut(signature).resolved_return_type = result;
        if function.kind() == SyntaxKind::GetAccessor {
            let symbol = checker.get_symbol_of_declaration(function);
            set_type(checker, symbol, any);
        }
    }
    let is_variable = |write: &Write| write.target.kind() == SyntaxKind::Identifier;
    let mut nullable = HashMap::<SymbolId, TypeFlags>::new();
    let mut order = Vec::new();
    // A property is found through the type of its object, so variables come
    // first. Until a cleared one gets its own turn it has type `any`: what
    // the checker derives from it meanwhile is then never too narrow.
    for (write, missing) in clears.iter().filter(|(write, _)| is_variable(write)) {
        let symbol = written(checker, write);
        if symbol.0 == 0 {
            continue;
        }
        let known = nullable.entry(symbol).or_insert_with(|| {
            order.push(symbol);
            TypeFlags::NONE
        });
        *known |= *missing;
        set_type(checker, symbol, any);
    }
    let any_array = checker.create_array_type(any);
    let mut refilled = HashSet::new();
    let mut refilled_symbols = HashSet::new();
    for write in stores.iter().filter(|write| is_variable(write)) {
        let symbol = written(checker, write);
        if symbol.0 != 0 && refilled_symbols.insert(symbol) {
            refilled.insert(checker.sym(symbol).value_declaration);
            if !nullable.contains_key(&symbol) {
                set_type(checker, symbol, any_array);
            }
        }
    }
    // An argument taken apart by a pattern has no record type either.
    let mut opened = patterns.into_iter().collect::<HashSet<_>>();
    let mut cleared = HashMap::new();
    let mut open_symbol = |checker: &mut Checker, write: &Write| {
        let symbol = written(checker, write);
        if symbol.0 != 0 {
            set_type(checker, symbol, any);
            opened.insert(checker.sym(symbol).value_declaration);
        }
        symbol
    };
    let mut opened_symbols = HashSet::new();
    for write in contradictions.iter().filter(|write| is_variable(write)) {
        opened_symbols.insert(open_symbol(checker, write));
    }
    order.retain(|symbol| !opened_symbols.contains(symbol));
    order.sort_by_key(|symbol| !self_contained(checker, *symbol));
    for symbol in order {
        let declared = if refilled_symbols.contains(&symbol) {
            any_array
        } else {
            set_type(checker, symbol, TypeId::NIL);
            checker.get_type_of_symbol(symbol)
        };
        let ty = checker.get_nullable_type(declared, nullable[&symbol]);
        set_type(checker, symbol, ty);
        cleared.insert(checker.sym(symbol).value_declaration, nullable[&symbol]);
    }
    for write in contradictions.iter().filter(|write| !is_variable(write)) {
        opened_symbols.insert(open_symbol(checker, write));
    }
    for write in stores.iter().filter(|write| !is_variable(write)) {
        let symbol = written(checker, write);
        if symbol.0 != 0 && !opened_symbols.contains(&symbol) {
            refilled.insert(checker.sym(symbol).value_declaration);
            set_type(checker, symbol, any_array);
        }
    }
    for (write, missing) in clears.iter().filter(|(write, _)| !is_variable(write)) {
        let symbol = written(checker, write);
        if symbol.0 != 0 && !opened_symbols.contains(&symbol) {
            let declared = checker.get_type_of_symbol(symbol);
            if !checker.ty(declared).flags.intersects(TypeFlags::ANY) {
                let ty = checker.get_nullable_type(declared, *missing);
                set_type(checker, symbol, ty);
                *cleared
                    .entry(checker.sym(symbol).value_declaration)
                    .or_insert(TypeFlags::NONE) |= *missing;
            }
        }
    }
    Reassigned {
        opened,
        cleared,
        refilled,
        members: candidates.members,
        missing,
    }
}

/// Whether `function` is part of an argument of a call.
pub(super) fn is_argument(function: Node) -> bool {
    let mut node = function;
    loop {
        let parent = node.parent();
        match parent.kind() {
            SyntaxKind::ReturnStatement => {
                node = hoisted_reads::owner(parent);
                if node.kind() == SyntaxKind::SourceFile {
                    return false;
                }
            }
            SyntaxKind::Block => return false,
            SyntaxKind::CallExpression | SyntaxKind::NewExpression => {
                return parent.expression() != node;
            }
            SyntaxKind::SourceFile
            | SyntaxKind::VariableDeclaration
            | SyntaxKind::ExpressionStatement
            | SyntaxKind::FunctionDeclaration
            | SyntaxKind::ClassDeclaration
            | SyntaxKind::ClassExpression => return false,
            _ => node = parent,
        }
    }
}

/// Every reader of `symbol` finds this type resolved.
fn set_type(checker: &mut Checker, symbol: SymbolId, ty: TypeId) {
    checker
        .value_symbol_links
        .get_by_id(&checker.symbols, symbol)
        .resolved_type = ty;
}

impl Lowerer<'_> {
    pub(super) fn install_reassigned(&mut self, reassigned: Reassigned) {
        for declaration in &reassigned.opened {
            let symbol = declaration.symbol().0;
            if symbol != 0 {
                self.native_dynamic_values.insert(symbol);
            }
        }
        self.reassigned = std::rc::Rc::new(reassigned);
    }

    fn referenced_declaration(&mut self, node: Node) -> Option<Node> {
        let name = match node.kind() {
            SyntaxKind::Identifier => node,
            SyntaxKind::PropertyAccessExpression => node.name(),
            _ => return None,
        };
        let symbol = self.symbol(name);
        (symbol != 0).then(|| self.checker.sym(SymbolId(symbol)).value_declaration)
    }

    /// Whether `node` reads a variable or property that has no static type.
    pub(super) fn reassigned_reference(&mut self, node: Node) -> bool {
        self.reassigned.missing.contains(&node)
            || !self.reassigned.opened.is_empty()
            && self
                .referenced_declaration(node)
                .is_some_and(|declaration| self.reassigned.opened.contains(&declaration))
    }

    /// What the variable or property that `node` reads may hold besides values
    /// of its type.
    pub(super) fn cleared_reference(&mut self, node: Node) -> Option<TypeFlags> {
        let node = receivers::reference_node(node);
        if self.reassigned.cleared.is_empty() || node.is_nil() {
            return None;
        }
        let declaration = self.referenced_declaration(node)?;
        self.reassigned.cleared.get(&declaration).copied()
    }
}
