//! Declaration views do not invent storage for runtime classes or open objects.
use super::*;
use source_frontend::prelude::{SignatureKind, get_source_file_of_node};

impl Lowerer<'_> {
    /// Erasing the implementation ABI can preserve a wider live JS value, but
    /// must not hide a demonstrably incompatible literal at a public boundary.
    pub(super) fn validate_declared_body(
        &mut self,
        function: Node,
        hint: &declarations::Hint,
        returns: &[Node],
    ) -> Result<(), String> {
        if let Some(expected) = &hint.ret {
            for &value in returns {
                if !value.is_nil() && self.declared_literal_conflict(value, expected) {
                    return Err(
                        self.refuse(value, "return value conflicts with public declaration")
                    );
                }
            }
        }
        for (parameter, slot) in receivers::parameters(function)
            .into_iter()
            .zip(&hint.params)
        {
            let Some(Type::Func {
                params,
                rest: false,
                ..
            }) = slot
            else {
                continue;
            };
            if parameter.name().kind() != SyntaxKind::Identifier
                || !parameter.initializer().is_nil()
            {
                continue;
            }
            let symbol = self.parameter_symbol(parameter);
            if symbol == 0 || !self.symbol_writes(function.body(), symbol).is_empty() {
                continue;
            }
            for call in self.calls_in_file(get_source_file_of_node(function), symbol) {
                if call.kind() != SyntaxKind::CallExpression {
                    continue;
                }
                for (argument, expected) in call.arguments().into_iter().zip(params) {
                    if argument.kind() == SyntaxKind::SpreadElement {
                        break;
                    }
                    if self.declared_literal_conflict(argument, expected) {
                        return Err(
                            self.refuse(argument, "argument conflicts with declared callback")
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn declared_literal_conflict(&mut self, value: Node, expected: &Type) -> bool {
        fn disjoint(left: &Type, right: &Type) -> bool {
            let scalar =
                |ty: &Type| matches!(ty, Type::F64 | Type::String | Type::Bool | Type::Bigint);
            scalar(left) && scalar(right) && left != right
        }
        let value = primitives::primitive_source(value);
        let checked = self.checker.get_type_at_location(value);
        let flags = self.checker.ty(checked).flags;
        if flags.intersects(TypeFlags::LITERAL) {
            return self
                .primitive_type(flags)
                .is_some_and(|ty| disjoint(&ty, expected));
        }
        // Only inspect freshly constructed values. A variable or a result
        // from another function may have a narrower view than its storage.
        match (value.kind(), expected) {
            (SyntaxKind::ObjectLiteralExpression, Type::Record { shape_id }) => {
                let Some(Type::Record { shape_id: source }) = self.type_id(checked) else {
                    return false;
                };
                self.records[*shape_id].fields.iter().any(|field| {
                    self.records[source].fields.iter().any(|actual| {
                        actual.name == field.name && disjoint(&actual.r#type, &field.r#type)
                    })
                })
            }
            (SyntaxKind::NewExpression, Type::Map { key, value }) => {
                matches!(self.map_type(checked), Some(Type::Map { key: k, value: v })
                    if disjoint(&k, key) || disjoint(&v, value))
            }
            _ => false,
        }
    }

    pub(super) fn declaration_projection(&mut self, id: TypeId) -> bool {
        if self.checker.ty(id).flags.intersects(TypeFlags::UNION) {
            let arms = self.checker.ty(id).types().to_vec();
            return arms.iter().any(|arm| self.declaration_projection(*arm));
        }
        let symbol = self.checker.ty(id).symbol();
        if symbol.0 == 0
            || self
                .checker
                .sym(symbol)
                .flags
                .intersects(SymbolFlags::CLASS)
        {
            return false;
        }
        // Public function/record views use the exported ABI, including callback
        // slots containing nominal references. Local classes, functions and
        // generic library containers must keep their execution-owned layouts.
        self.checker
            .sym(symbol)
            .declarations
            .iter()
            .any(|declaration| {
                let file = source_file_info(get_source_file_of_node(*declaration));
                is_declaration(&file.file_name)
                    && crate::project::standard_lib_name(&file.file_name).is_none()
            })
    }

    pub(super) fn declaration_owning_type(&mut self, id: TypeId) -> bool {
        if !self
            .checker
            .ty(id)
            .flags
            .intersects(TypeFlags::OBJECT | TypeFlags::INTERSECTION)
            || self.checker.is_array_type(id)
            || self.checker.is_tuple_type(id)
            || !self
                .checker
                .get_signatures_of_type(id, SignatureKind::CALL)
                .is_empty()
            || !self
                .checker
                .get_signatures_of_type(id, SignatureKind::CONSTRUCT)
                .is_empty()
        {
            return false;
        }
        let symbol = self.checker.ty(id).symbol();
        if symbol.0 != 0 {
            let info = self.checker.sym(symbol);
            if self.declaration_abi && std::env::var_os("JS_RUST_TRACE_DECLARATION_ABI").is_some() {
                let declaration = info.value_declaration;
                eprintln!(
                    "js-rust declaration ABI: type={id:?} symbol={} flags={:?} declaration={:?} file={}",
                    info.name,
                    info.flags,
                    if declaration.is_nil() {
                        SyntaxKind::Unknown
                    } else {
                        declaration.kind()
                    },
                    if declaration.is_nil() {
                        "<none>".to_string()
                    } else {
                        source_file_info(get_source_file_of_node(declaration))
                            .file_name
                            .to_string()
                    }
                );
            }
            if info
                .flags
                .intersects(SymbolFlags::VALUE_MODULE | SymbolFlags::NAMESPACE_MODULE)
            {
                // `typeof import("pkg")` is an identity-bearing module
                // namespace, not a closed Rust struct containing a snapshot of
                // every export. Large declaration packages make that mistake
                // especially visible: mutually-referential exports create a
                // recursive record and copying it would lose live bindings.
                // The execution view supplies the native namespace capsule at
                // actual value sites; the declaration ABI carries it opaquely.
                return true;
            }
            let declaration = info.value_declaration;
            let declaration_file = (!declaration.is_nil())
                .then(|| source_file_info(get_source_file_of_node(declaration)));
            let declaration_only = declaration_file
                .as_ref()
                .is_some_and(|file| is_declaration(&file.file_name));
            let external_declaration = declaration_file.as_ref().is_some_and(|file| {
                is_declaration(&file.file_name)
                    && crate::project::standard_lib_name(&file.file_name).is_none()
            });
            if info.flags.intersects(SymbolFlags::CLASS) && declaration_only {
                // A nominal reference crosses the checked/execution graph boundary
                // as its owning value. The execution graph owns the class layout.
                return true;
            }
            if external_declaration
                && info.flags.intersects(SymbolFlags::INTERFACE)
                && info.flags.intersects(SymbolFlags::VALUE)
            {
                // JavaScript libraries commonly publish a runtime constructor
                // as an interface plus a same-named `declare const` construct
                // signature. The interface is the nominal instance view of
                // that live object, not a record to recursively copy. This is
                // the declaration equivalent of `class`; treating it as an
                // owning value also prevents fluent generic APIs from
                // expanding their complete conditional-type graph.
                return true;
            }
        }
        if !self.declaration_abi {
            return false;
        }
        let indexes = self.checker.get_index_infos_of_type(id).to_vec();
        // An open record's declared fields are views, not an exhaustive key set.
        // Keep index payloads, extra keys and object identity in the owning ABI.
        !indexes.is_empty()
            && !self.checker.get_properties_of_type(id).is_empty()
            && indexes.iter().all(|index| {
                self.checker
                    .ty(self.checker.index_info(*index).key_type)
                    .flags
                    .intersects(TypeFlags::STRING | TypeFlags::NUMBER)
            })
    }
}
