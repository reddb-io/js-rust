use super::*;

fn function(node: Node) -> bool {
    matches!(
        node.kind(),
        SyntaxKind::ArrowFunction
            | SyntaxKind::FunctionExpression
            | SyntaxKind::FunctionDeclaration
    )
}
fn require(node: Node) -> Option<Node> {
    if node.kind() != SyntaxKind::CallExpression
        || node.expression().kind() != SyntaxKind::Identifier
        || node.expression().text() != "require"
        || node.arguments().len() != 1
    {
        return None;
    }
    let arg = node.arguments().get(0);
    (arg.kind() == SyntaxKind::StringLiteral).then_some(arg)
}
fn exports_object(node: Node) -> bool {
    node.kind() == SyntaxKind::PropertyAccessExpression
        && node.name().text() == "exports"
        && node.expression().kind() == SyntaxKind::Identifier
        && node.expression().text() == "module"
}

// JavaScript's unannotated parameters may be polymorphic. Use visible
// scalar operations as hints, and always report the chosen specialization.
fn js_hint(body: Node, name: &str) -> Scalar {
    fn visit(node: Node, name: &str, hint: &mut Scalar) {
        if node.kind() == SyntaxKind::Identifier && node.text() == name {
            let parent = node.parent();
            match parent.kind() {
                SyntaxKind::PropertyAccessExpression
                    if parent.expression() == node
                        && matches!(
                            parent.name().text(),
                            "length"
                                | "toUpperCase"
                                | "toLowerCase"
                                | "includes"
                                | "startsWith"
                                | "endsWith"
                        ) =>
                {
                    *hint = Scalar::Text
                }
                SyntaxKind::IfStatement if parent.expression() == node => *hint = Scalar::Bool,
                SyntaxKind::ConditionalExpression if parent.condition() == node => {
                    *hint = Scalar::Bool
                }
                SyntaxKind::PrefixUnaryExpression
                    if parent.operator() == SyntaxKind::ExclamationToken =>
                {
                    *hint = Scalar::Bool
                }
                SyntaxKind::TemplateSpan if *hint == Scalar::Unknown => *hint = Scalar::Text,
                SyntaxKind::BinaryExpression => {
                    let op = parent.operator_token().kind();
                    let other = if parent.left() == node {
                        parent.right()
                    } else {
                        parent.left()
                    };
                    match op {
                        SyntaxKind::AmpersandAmpersandToken | SyntaxKind::BarBarToken => {
                            *hint = Scalar::Bool
                        }
                        SyntaxKind::PlusToken
                        | SyntaxKind::EqualsEqualsEqualsToken
                        | SyntaxKind::ExclamationEqualsEqualsToken => {
                            if let Some((_, ty)) = body::literal(other) {
                                *hint = ty;
                            }
                        }
                        SyntaxKind::MinusToken
                        | SyntaxKind::AsteriskToken
                        | SyntaxKind::SlashToken
                        | SyntaxKind::PercentToken
                        | SyntaxKind::AsteriskAsteriskToken => *hint = Scalar::Number,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        node.for_each_child(&mut |child| {
            visit(child, name, hint);
            false
        });
    }
    let mut hint = Scalar::Unknown;
    visit(body, name, &mut hint);
    if hint == Scalar::Unknown {
        Scalar::Number
    } else {
        hint
    }
}

impl Library<'_> {
    pub(super) fn add_file(&mut self, file: Node) -> Result<usize, String> {
        let path = source_file_info(file).file_name.to_string();
        if let Some(index) = self.units.iter().position(|u| u.path == path) {
            return Ok(index);
        }
        let i = self.units.len();
        self.units.push(Unit {
            file,
            path,
            relative: PathBuf::new(),
            ident: String::new(),
            functions: BTreeMap::new(),
            constants: BTreeMap::new(),
            imports: BTreeMap::new(),
            exports: BTreeMap::new(),
        });
        for stmt in file.statements() {
            let flags = stmt.modifier_flags();
            let exported = flags.intersects(ModifierFlags::EXPORT);
            if flags.intersects(ModifierFlags::AMBIENT) {
                continue;
            }
            match stmt.kind() {
                SyntaxKind::ImportDeclaration => {
                    let Some(spec) = modules::runtime_specifier(stmt) else {
                        continue;
                    };
                    let clause = stmt.import_clause();
                    if clause.is_nil() {
                        return Err(self.error(
                            i,
                            stmt,
                            "side-effect imports require application initialization",
                        ));
                    }
                    let target = self.resolve(i, spec)?;
                    if !clause.name().is_nil() {
                        self.bind_import(i, clause.name(), &target, "default")?;
                    }
                    let bindings = clause.named_bindings();
                    if !bindings.is_nil() {
                        if bindings.kind() == SyntaxKind::NamespaceImport {
                            self.bind_import(i, bindings.name(), &target, "*")?;
                        } else {
                            for item in bindings.elements() {
                                if !item.is_type_only() {
                                    self.bind_import(
                                        i,
                                        item.name(),
                                        &target,
                                        item.property_name_or_name().text(),
                                    )?;
                                }
                            }
                        }
                    }
                }
                SyntaxKind::ExportDeclaration => {
                    if stmt.is_type_only() {
                        continue;
                    }
                    let clause = stmt.export_clause();
                    if clause.is_nil() || clause.kind() != SyntaxKind::NamedExports {
                        return Err(self.error(i, stmt, "use named re-exports for editable Rust"));
                    }
                    let target = modules::runtime_specifier(stmt)
                        .map(|s| self.resolve(i, s))
                        .transpose()?;
                    for item in clause.elements() {
                        if item.is_type_only() {
                            continue;
                        }
                        let key = item.property_name_or_name().text().to_string();
                        let name = item.name().text().to_string();
                        if let Some(t) = &target {
                            let slot = format!(":export:{name}");
                            self.units[i].imports.insert(
                                slot.clone(),
                                Import {
                                    target: t.clone(),
                                    member: key,
                                },
                            );
                            self.units[i].exports.insert(name, slot);
                        } else {
                            self.units[i].exports.insert(name, key);
                        }
                    }
                }
                SyntaxKind::ExportAssignment => {
                    self.export_value(
                        i,
                        "default",
                        primitives::primitive_source(stmt.expression()),
                    )?;
                }
                SyntaxKind::FunctionDeclaration => {
                    if stmt.body().is_nil() {
                        continue;
                    }
                    let name = if stmt.name().is_nil() {
                        "default_export"
                    } else {
                        stmt.name().text()
                    };
                    self.declare_function(i, name, stmt)?;
                    if exported {
                        let public = if flags.intersects(ModifierFlags::DEFAULT) {
                            "default"
                        } else {
                            name
                        };
                        self.units[i].exports.insert(public.into(), name.into());
                    }
                }
                SyntaxKind::VariableStatement => {
                    let list = stmt.declaration_list();
                    for declaration in list.declarations().nodes() {
                        let left = declaration.name();
                        let value = primitives::primitive_source(declaration.initializer());
                        if value.is_nil() {
                            return Err(self.error(i, declaration, "missing initializer"));
                        }
                        if let Some(spec) = require(value) {
                            if !commonjs::ambient(self.checker, value.expression()) {
                                return Err(self.error(i, value, "shadowed require"));
                            }
                            let target = self.resolve(i, spec)?;
                            match left.kind() {
                                SyntaxKind::Identifier => {
                                    self.bind_import(i, left, &target, "*")?
                                }
                                SyntaxKind::ObjectBindingPattern => {
                                    for binding in left.elements() {
                                        if !binding.dot_dot_dot_token().is_nil()
                                            || !binding.initializer().is_nil()
                                        {
                                            return Err(self.error(
                                                i,
                                                binding,
                                                "unsupported require binding",
                                            ));
                                        }
                                        let key = if binding.property_name().is_nil() {
                                            binding.name()
                                        } else {
                                            binding.property_name()
                                        };
                                        self.bind_import(i, binding.name(), &target, key.text())?;
                                    }
                                }
                                _ => {
                                    return Err(self.error(i, left, "unsupported require binding"));
                                }
                            }
                            continue;
                        }
                        if left.kind() != SyntaxKind::Identifier
                            || !list.flags().intersects(NodeFlags::CONST)
                        {
                            return Err(self.error(
                                i,
                                declaration,
                                "module state must be a named constant",
                            ));
                        }
                        let name = left.text();
                        if function(value) {
                            self.declare_function(i, name, value)?;
                        } else {
                            self.units[i].constants.insert(name.into(), value);
                        }
                        if exported {
                            self.units[i].exports.insert(name.into(), name.into());
                        }
                    }
                }
                SyntaxKind::ExpressionStatement => {
                    let x = stmt.expression();
                    if x.kind() == SyntaxKind::StringLiteral && x.text() == "use strict" {
                        continue;
                    }
                    if x.kind() != SyntaxKind::BinaryExpression
                        || x.operator_token().kind() != SyntaxKind::EqualsToken
                    {
                        return Err(self.error(
                            i,
                            x,
                            "top-level side effects require a binary build",
                        ));
                    }
                    let lhs = x.left();
                    let value = primitives::primitive_source(x.right());
                    if exports_object(lhs) {
                        if !commonjs::ambient(self.checker, lhs.expression()) {
                            return Err(self.error(i, lhs, "shadowed module"));
                        }
                        if value.kind() == SyntaxKind::ObjectLiteralExpression {
                            for property in value.properties() {
                                let (name, value) = match property.kind() {
                                    SyntaxKind::ShorthandPropertyAssignment => {
                                        (property.name(), property.name())
                                    }
                                    SyntaxKind::PropertyAssignment => {
                                        (property.name(), property.initializer())
                                    }
                                    _ => {
                                        return Err(self.error(
                                            i,
                                            property,
                                            "unsupported CommonJS export",
                                        ));
                                    }
                                };
                                if !matches!(
                                    name.kind(),
                                    SyntaxKind::Identifier | SyntaxKind::StringLiteral
                                ) {
                                    return Err(self.error(i, name, "computed export"));
                                }
                                self.export_value(i, name.text(), value)?;
                            }
                        } else {
                            self.export_value(i, "default", value)?;
                        }
                    } else if lhs.kind() == SyntaxKind::PropertyAccessExpression
                        && (exports_object(lhs.expression())
                            || (lhs.expression().kind() == SyntaxKind::Identifier
                                && lhs.expression().text() == "exports"))
                    {
                        self.export_value(i, lhs.name().text(), value)?;
                    } else {
                        return Err(self.error(i, x, "top-level assignment needs a binary build"));
                    }
                }
                SyntaxKind::InterfaceDeclaration
                | SyntaxKind::TypeAliasDeclaration
                | SyntaxKind::EmptyStatement => {}
                _ => {
                    return Err(self.error(
                        i,
                        stmt,
                        &format!("unsupported library declaration {:?}", stmt.kind()),
                    ));
                }
            }
        }
        if i == 0
            && self.units[i].exports.is_empty()
            && source_file_info(file).external_module_indicator.is_nil()
        {
            for name in self.units[i].functions.keys().cloned().collect::<Vec<_>>() {
                self.units[i].exports.insert(name.clone(), name);
            }
        }
        Ok(i)
    }

    fn resolve(&mut self, i: usize, spec: Node) -> Result<Target, String> {
        let name = spec.text();
        let file = self.units[i].file;
        let resolved = program::get_resolved_module_from_module_specifier(file, spec);
        let mut target = resolved
            .as_ref()
            .map(program::get_source_file_for_resolved_module)
            .unwrap_or(Node::NIL);
        if target.is_nil() {
            let sym = self.checker.get_symbol_at_location(spec, false);
            if sym.0 != 0 {
                target = self.checker.sym(sym).value_declaration;
            }
        }
        let local = name.starts_with('.') || Path::new(name).is_absolute();
        if !target.is_nil() && target.kind() == SyntaxKind::SourceFile {
            let path = source_file_info(target).file_name.to_string();
            let package = |s: &str| {
                s.replace('\\', "/")
                    .split('/')
                    .any(|c| c.eq_ignore_ascii_case("node_modules"))
            };
            if !is_declaration(&path)
                && !package(&path)
                && !resolved.as_ref().is_some_and(|r| package(&r.original_path))
                && (local
                    || !resolved
                        .as_ref()
                        .is_some_and(|r| r.is_external_library_import))
            {
                return self.add_file(target).map(Target::Local);
            }
        }
        if local {
            return Err(self.error(i, spec, &format!("cannot resolve local source {name:?}")));
        }
        self.dependencies.insert(name.to_string());
        Ok(Target::External(name.into()))
    }
    fn bind_import(
        &mut self,
        i: usize,
        name: Node,
        target: &Target,
        member: &str,
    ) -> Result<(), String> {
        if name.kind() != SyntaxKind::Identifier {
            return Err(self.error(i, name, "named imports required"));
        }
        self.units[i].imports.insert(
            name.text().into(),
            Import {
                target: target.clone(),
                member: member.into(),
            },
        );
        Ok(())
    }
    fn export_value(&mut self, i: usize, name: &str, value: Node) -> Result<(), String> {
        let key = if name == "default" {
            "default_export"
        } else {
            name
        };
        let local = if value.kind() == SyntaxKind::Identifier {
            value.text()
        } else if function(value) {
            self.declare_function(i, key, value)?;
            key
        } else {
            self.units[i].constants.insert(key.into(), value);
            key
        };
        self.units[i].exports.insert(name.into(), local.into());
        Ok(())
    }
    fn declare_function(&mut self, i: usize, name: &str, node: Node) -> Result<(), String> {
        if node.modifier_flags().intersects(ModifierFlags::ASYNC)
            || (node.kind() != SyntaxKind::ArrowFunction && !node.asterisk_token().is_nil())
            || !node.type_parameters().is_empty()
        {
            return Err(self.error(
                i,
                node,
                "async, generator and generic functions require the full backend",
            ));
        }
        let mut args = Vec::new();
        for p in node.parameters() {
            if p.name().kind() != SyntaxKind::Identifier
                || !p.initializer().is_nil()
                || !p.question_token().is_nil()
                || !p.dot_dot_dot_token().is_nil()
            {
                return Err(self.error(i, p, "expected a required scalar parameter"));
            }
            let ty = self.checker.get_type_at_location(p.name());
            let mut param = scalar(self.checker, ty);
            if param == Scalar::Unknown
                && parameter_abi::is_javascript(node)
                && (ty.is_nil() || self.checker.ty(ty).flags.intersects(TypeFlags::ANY))
            {
                param = js_hint(node.body(), p.name().text());
                self.assumptions.insert(format!(
                    "{}.{}({}) uses {} for an untyped JS parameter.",
                    Path::new(&self.units[i].path)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .escape_default(),
                    name.escape_default(),
                    p.name().text().escape_default(),
                    param.rust()
                ));
            }
            if matches!(param, Scalar::Unknown | Scalar::Void) {
                return Err(self.error(i, p, "expected number, string or boolean"));
            }
            args.push((p.name().text().into(), param));
        }
        let sig = self.checker.get_signature_from_declaration(node);
        let result = if sig.0 == 0 {
            Scalar::Unknown
        } else {
            let ty = self.checker.get_return_type_of_signature(sig);
            scalar(self.checker, ty)
        };
        if self.units[i]
            .functions
            .insert(
                name.into(),
                FunctionInfo {
                    node,
                    name: name.into(),
                    args,
                    result,
                },
            )
            .is_some()
        {
            return Err(self.error(i, node, "duplicate function name"));
        }
        Ok(())
    }
}
