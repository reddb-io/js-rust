//! Source-checker identities are adapted to owned js-rust value layouts.
use super::*;

impl Lowerer<'_> {
    /// Aggregate slots need owning values even when the semantic source type
    /// has no payload. Keep type_id's unit/never meaning separate from storage.
    pub(super) fn aggregate_slot_type(&mut self, id: TypeId) -> Option<Type> {
        let plain_iterable = |source: TypeId| {
            let symbol = self.checker.ty(source).symbol();
            symbol.0 != 0
                && self.checker.sym(symbol).name.as_ref() == "Iterable"
                && self.standard_iterator_type(source)
        };
        if plain_iterable(id)
            || (self.checker.ty(id).flags.intersects(TypeFlags::UNION)
                && self
                    .checker
                    .ty(id)
                    .types()
                    .iter()
                    .copied()
                    .any(plain_iterable))
        {
            // Iterable is a protocol, not a generator layout: arrays, Sets,
            // generators and user iterables must share the owning slot without
            // projecting their identity to any one implementation.
            return Some(Type::Dyn);
        }
        if self.checker.ty(id).flags.intersects(TypeFlags::UNION)
            && self
                .checker
                .ty(id)
                .types()
                .iter()
                .any(|arm| self.checker.ty(*arm).flags.intersects(TypeFlags::VOID))
        {
            // A callback returning `void | Promise<T>` may yield undefined
            // or a live Promise. A single owning Dyn slot carries both.
            return Some(Type::Dyn);
        }
        if self
            .checker
            .ty(id)
            .flags
            .intersects(TypeFlags::NULL | TypeFlags::UNDEFINED | TypeFlags::NEVER | TypeFlags::VOID)
        {
            Some(Type::Dyn)
        } else {
            self.type_id(id).map(|ty| match ty {
                Type::Null | Type::Undefined | Type::Void => Type::Dyn,
                ty => ty,
            })
        }
    }

    fn global_object_type(&self, id: TypeId) -> bool {
        let global = |source: TypeId| {
            let symbol = self.checker.ty(source).symbol();
            if symbol.0 == 0 {
                return false;
            }
            let symbol = self.checker.sym(symbol);
            match symbol.name.as_ref() {
                "globalThis" => true,
                "Window" => symbol.declarations.iter().any(|declaration| {
                    crate::project::standard_lib_name(
                        &source_file_info(source_frontend::prelude::get_source_file_of_node(
                            *declaration,
                        ))
                        .file_name,
                    )
                    .is_some()
                }),
                _ => false,
            }
        };
        global(id)
            || (self
                .checker
                .ty(id)
                .flags
                .intersects(TypeFlags::INTERSECTION)
                && self.checker.ty(id).types().iter().copied().any(global))
    }

    fn opaque_object_type(&self, id: TypeId) -> bool {
        if self
            .checker
            .ty(id)
            .flags
            .intersects(TypeFlags::NON_PRIMITIVE)
        {
            return true;
        }
        let symbol = self.checker.ty(id).symbol();
        if symbol.0 == 0 {
            return false;
        }
        let symbol = self.checker.sym(symbol);
        symbol.name.as_ref() == "Object"
            && symbol.declarations.iter().any(|decl| {
                decl.kind() == SyntaxKind::InterfaceDeclaration
                    && crate::project::standard_lib_name(
                        &source_file_info(source_frontend::prelude::get_source_file_of_node(*decl))
                            .file_name,
                    ) == Some("lib.es5.d.ts")
            })
    }
    pub(super) fn primitive_type(&self, flags: TypeFlags) -> Option<Type> {
        if flags.intersects(TypeFlags::BIG_INT_LIKE) {
            Some(Type::Bigint)
        } else if flags.intersects(TypeFlags::NUMBER_LIKE) {
            Some(Type::F64)
        } else if flags.intersects(TypeFlags::STRING_LIKE) {
            Some(Type::String)
        } else if flags.intersects(TypeFlags::ES_SYMBOL_LIKE) {
            Some(Type::Symbol)
        } else if flags.intersects(TypeFlags::BOOLEAN_LIKE) {
            Some(Type::Bool)
        } else {
            None
        }
    }
    pub(super) fn type_id(&mut self, id: TypeId) -> Option<Type> {
        {
            // lib.es5's `IArguments` is the arguments object, which the
            // native frontend always lowers as an array of erased values
            // (`var args = arguments; args.length` in Babel helpers).
            let symbol = self.checker.ty(id).symbol().0;
            if symbol != 0 {
                let info = self.checker.sym(source_frontend::prelude::SymbolId(symbol));
                if info.name.as_ref() == "IArguments"
                    && info.declarations.iter().all(|declaration| {
                        !declaration.is_nil()
                            && crate::project::standard_lib_name(
                                &source_file_info(get_source_file_of_node(*declaration)).file_name,
                            )
                            .is_some()
                    })
                {
                    return Some(Type::Array {
                        elem: Box::new(Type::Dyn),
                    });
                }
                // lib.es5's `DateConstructor` (`instanceOf: Date` in js-yaml's
                // timestamp type) is the native Date constructor value.
                if info.name.as_ref() == "DateConstructor"
                    && !info.declarations.is_empty()
                    && info.declarations.iter().all(|declaration| {
                        !declaration.is_nil()
                            && crate::project::standard_lib_name(
                                &source_file_info(get_source_file_of_node(*declaration)).file_name,
                            )
                            .is_some()
                    })
                {
                    return Some(Type::Dyn);
                }
                // lib.es2021's WeakRef / FinalizationRegistry instances are
                // native weak values, never records of their method surface
                // (thread-stream keeps `new FinalizationRegistry(...)` in a
                // slot shared with its FakeFinalizationRegistry fallback).
                if matches!(info.name.as_ref(), "WeakRef" | "FinalizationRegistry")
                    && !info.declarations.is_empty()
                    && info.declarations.iter().all(|declaration| {
                        !declaration.is_nil()
                            && crate::project::standard_lib_name(
                                &source_file_info(get_source_file_of_node(*declaration)).file_name,
                            )
                            .is_some()
                    })
                {
                    return Some(Type::Dyn);
                }
            }
        }
        if self.standard_path_namespace_type(id) {
            // `path.posix` and `path.win32` are immutable strategy objects.
            // Keep the selected strategy as a compact native discriminant;
            // calls on it are lowered by namespace_values.rs.
            return Some(Type::Bool);
        }
        if self.bun_file_type(id) {
            // A native BunFile handle owns only its validated path. Operations
            // in bun.rs preserve the BunFile brand at their call boundary.
            return Some(Type::String);
        }
        if self.bun_crypto_hasher_type(id) {
            return Some(Type::CryptoHash);
        }
        if self.crypto_sign_type(id) {
            return Some(Type::CryptoSign);
        }
        if self.timer_handle_type(id) {
            return Some(Type::F64);
        }
        if self.sqlite_database_type(id) {
            // The first native frontend keeps this opaque kernel handle in a
            // numeric slot. Only sqlite.rs may construct or consume it.
            return Some(Type::F64);
        }
        // V8's `Error.prepareStackTrace` hook is declared as a method but is
        // absent unless installed; its slot is an owning optional value.
        {
            let symbol = self.checker.ty(id).symbol().0;
            if symbol != 0
                && self.primitive_symbol(symbol, "prepareStackTrace", Some("ErrorConstructor"))
            {
                return Some(Type::Dyn);
            }
        }
        if let Some(ty) = self.declared_callable_type(id) {
            return ty;
        }
        // This structural platform interface is a view of a thrown owning
        // value. Its annotation must not turn Error into a checked record.
        if self.standard_errno_type(id) {
            return Some(Type::Dyn);
        }
        // Broad annotations describe no closed layout. Retain the actual
        // owning value rather than projecting it into an empty record or
        // recursively treating Object's prototype methods as data fields.
        if self.opaque_object_type(id) || self.raw_json_type(id) {
            return Some(Type::Dyn);
        }
        if let Some(ty) = self.standard_callable_type(id) {
            return Some(ty);
        }
        if let Some(ty) = self.json_callable_type(id) {
            return Some(ty);
        }
        if let Some(ty) = self.regex_callable_type(id) {
            return Some(ty);
        }
        if let Some(ty) = self.number_predicate_type(id) {
            return Some(ty);
        }
        if let Some(ty) = self.number_parser_type(id) {
            return Some(ty);
        }
        if self.data_types.contains(&id) {
            return Some(Type::Dyn);
        }
        // Another instantiation of an interface a class implements
        // (`class CacheResponse<T> implements ReckerResponse<T>` held as
        // `ReckerResponse<unknown>`): it also holds owning class instances.
        {
            let symbol = self.checker.ty(id).symbol();
            if symbol.0 != 0
                && self
                    .checker
                    .sym(symbol)
                    .flags
                    .intersects(SymbolFlags::INTERFACE)
                && !self.data_types.is_empty()
            {
                let declared = self.checker.get_declared_type_of_symbol(symbol);
                if declared != id && self.data_types.contains(&declared) {
                    return Some(Type::Dyn);
                }
            }
        }
        // A constructor-only annotation (`new (...) => Like`, not a declared
        // class) describes a runtime constructor value: keep the owning value;
        // `new` constructs dynamically and checks the declared instance view.
        if self.checker.ty(id).flags.intersects(TypeFlags::OBJECT)
            && !self
                .checker
                .get_signatures_of_type(id, source_frontend::prelude::SignatureKind::CONSTRUCT)
                .is_empty()
            && self
                .checker
                .get_signatures_of_type(id, source_frontend::prelude::SignatureKind::CALL)
                .is_empty()
            && self.checker.get_properties_of_type(id).is_empty()
            && self.checker.ty(id).symbol().0 != 0
            && self
                .checker
                .sym(self.checker.ty(id).symbol())
                .declarations
                .iter()
                .all(|declaration| {
                    matches!(
                        declaration.kind(),
                        SyntaxKind::ConstructorType | SyntaxKind::TypeLiteral
                    )
                })
        {
            return Some(Type::Dyn);
        }
        if self.standard_crypto_key_type(id) {
            // Native Web Crypto keeps imported PKCS8 material in an owning,
            // non-script-visible byte handle. Only crypto.rs may consume it.
            return Some(Type::bytes());
        }
        if self.standard_array_buffer_type(id) {
            return Some(Type::Dyn);
        }
        if self.standard_url_type(id) {
            // URL is an identity-bearing runtime value with native property
            // dispatch. Structural interface views must not turn it into a
            // copied record or lose its brand when it enters a union.
            return Some(Type::Dyn);
        }
        if self.standard_search_params_type(id) || self.net_block_list_type(id) {
            return Some(Type::Dyn);
        }
        if self.standard_async_iterator_type(id) {
            // This protocol can be implemented by a generator or a user
            // object. Preserve the receiver and its live cursor through
            // next/return/throw instead of projecting a record of methods.
            return Some(Type::Dyn);
        }
        if self.global_object_type(id) {
            // `typeof globalThis` and the DOM `Window` view (as in UMD
            // `typeof self == 'object' && self`) describe the host global
            // object, not a closed record layout.
            return Some(Type::Dyn);
        }
        if self.standard_fetch_value_type(id) {
            // Response and Headers are native identity-bearing host values.
            // Their TypeScript interfaces are usage views, not exhaustive
            // record storage, and distinct libraries project different
            // method sets over the same runtime object.
            return Some(Type::Dyn);
        }
        // A specialized type parameter lowers as its single instantiation
        // when that type has a representation; otherwise it stays erased.
        if let Some(argument) = self.generic_specializations.get(&id).copied()
            && let Some(ty) = self.type_id(argument)
        {
            return Some(ty);
        }
        if self.checker.ty(id).flags.intersects(
            TypeFlags::ANY
                | TypeFlags::UNKNOWN
                | TypeFlags::TYPE_PARAMETER
                | TypeFlags::CONDITIONAL,
        ) {
            // Awaited<T> can remain an unresolved conditional type inside
            // an erased generic function. Its value needs the same owning
            // dynamic slot as T itself.
            return Some(Type::Dyn);
        }
        if let Some(ty) = self.primitive_type(self.checker.ty(id).flags) {
            return Some(ty);
        }
        if self
            .checker
            .ty(id)
            .flags
            .intersects(TypeFlags::INTERSECTION)
        {
            let parts = self.checker.ty(id).types().to_vec();
            // Error & { attempts?: number } adds properties to the same
            // throwable instance. A structural record projection would lose
            // its brand and reject fields that have not been assigned yet.
            if parts
                .iter()
                .any(|part| self.primitive_symbol(self.checker.ty(*part).symbol().0, "Error", None))
                && parts.iter().all(|part| {
                    self.checker.ty(*part).flags.intersects(TypeFlags::OBJECT)
                        && self
                            .checker
                            .get_signatures_of_type(
                                *part,
                                source_frontend::prelude::SignatureKind::CALL,
                            )
                            .is_empty()
                        && self
                            .checker
                            .get_signatures_of_type(
                                *part,
                                source_frontend::prelude::SignatureKind::CONSTRUCT,
                            )
                            .is_empty()
                })
            {
                return Some(Type::Dyn);
            }
            if parts.iter().any(|part| {
                self.checker
                    .ty(*part)
                    .flags
                    .intersects(TypeFlags::STRING_LIKE)
            }) && parts.iter().all(|part| {
                self.checker
                    .ty(*part)
                    .flags
                    .intersects(TypeFlags::STRING_LIKE)
                    || (self.checker.ty(*part).flags.intersects(TypeFlags::OBJECT)
                        && self.checker.get_properties_of_type(*part).is_empty()
                        && self.checker.get_index_infos_of_type(*part).is_empty()
                        && self
                            .checker
                            .get_signatures_of_type(
                                *part,
                                source_frontend::prelude::SignatureKind::CALL,
                            )
                            .is_empty()
                        && self
                            .checker
                            .get_signatures_of_type(
                                *part,
                                source_frontend::prelude::SignatureKind::CONSTRUCT,
                            )
                            .is_empty())
            }) {
                // `string & {}` is a common open string arm in literal
                // unions. The empty object constraint carries no value data.
                return Some(Type::String);
            }
            // `symbol & { __type?: T }` (raffel's ExtensionKey): a phantom
            // brand of optional properties only. Every primitive value
            // satisfies it (reading the absent member yields undefined), so
            // the value is the primitive.
            let primitives = parts
                .iter()
                .filter_map(|part| self.primitive_type(self.checker.ty(*part).flags))
                .collect::<Vec<_>>();
            if let [primitive] = primitives.as_slice()
                && parts.iter().all(|part| {
                    self.primitive_type(self.checker.ty(*part).flags).is_some()
                        || (self.checker.ty(*part).flags.intersects(TypeFlags::OBJECT)
                            && !self.checker.is_array_type(*part)
                            && self.checker.get_index_infos_of_type(*part).is_empty()
                            && self
                                .checker
                                .get_signatures_of_type(
                                    *part,
                                    source_frontend::prelude::SignatureKind::CALL,
                                )
                                .is_empty()
                            && self
                                .checker
                                .get_signatures_of_type(
                                    *part,
                                    source_frontend::prelude::SignatureKind::CONSTRUCT,
                                )
                                .is_empty()
                            && self
                                .checker
                                .get_properties_of_type(*part)
                                .to_vec()
                                .into_iter()
                                .all(|property| {
                                    self.checker
                                        .sym(property)
                                        .flags
                                        .intersects(SymbolFlags::OPTIONAL)
                                }))
                })
            {
                return Some(primitive.clone());
            }
            // A primitive narrowed by an object/array guard (`string & any[]`
            // after `Array.isArray(stack)`) has no ordinary value of both
            // kinds. Keep the owning dynamic value and its runtime checks.
            let primitive = parts.iter().any(|part| {
                self.checker.ty(*part).flags.intersects(
                    TypeFlags::STRING_LIKE | TypeFlags::NUMBER_LIKE | TypeFlags::BOOLEAN_LIKE,
                )
            });
            let object = parts.iter().any(|part| {
                self.checker.is_array_type(*part)
                    || (self.checker.ty(*part).flags.intersects(TypeFlags::OBJECT)
                        && (!self.checker.get_properties_of_type(*part).is_empty()
                            || !self.checker.get_index_infos_of_type(*part).is_empty()))
            });
            if primitive && object {
                return Some(Type::Dyn);
            }
            // `Transform & import('node:zlib').Zlib` (undici's
            // DecompressorStream): a stream member keeps the intersection the
            // same open, identity-bearing owner as the stream annotation.
            let stream_class = |lowerer: &Self, part: TypeId| {
                let symbol = lowerer.checker.ty(part).symbol();
                symbol.0 != 0 && {
                    let info = lowerer.checker.sym(symbol);
                    matches!(
                        info.name.as_ref(),
                        "Transform" | "Duplex" | "PassThrough" | "Readable" | "Writable"
                    ) && info.declarations.iter().any(|declaration| {
                        !declaration.is_nil()
                            && source_file_info(source_frontend::prelude::get_source_file_of_node(
                                *declaration,
                            ))
                            .file_name
                            .replace('\\', "/")
                            .ends_with("/@types/node/stream.d.ts")
                    })
                }
            };
            if parts.len() > 1 && parts.iter().any(|part| stream_class(self, *part)) {
                return Some(Type::Dyn);
            }
        }
        let symbol = self.checker.ty(id).symbol().0;
        // Wrapper interfaces also accept primitives: preserve the actual tag.
        if ["Number", "String", "Boolean"]
            .iter()
            .any(|name| self.primitive_symbol(symbol, name, None))
        {
            return Some(Type::Dyn);
        }
        if self.standard_stats_type(id) {
            return Some(Type::Stats);
        }
        if self.standard_statfs_type(id) {
            return Some(Type::Array {
                elem: Box::new(Type::F64),
            });
        }
        if self.standard_dirent_type(id) {
            return Some(Type::Dirent);
        }
        if self.node_stream_owning_type(id) {
            // Node streams are open nominal objects: the annotation may refer
            // to process stdio, files, sockets or user-provided subclasses.
            // Keep the owning value and do not invent its operations here.
            return Some(Type::Dyn);
        }
        if self.web_stream_owning_type(id) {
            // WHATWG streams, readers and read-result records carry native
            // identity and lock state. Keep them behind the dynamic ABI so a
            // Bun pipe is never copied into a structural record.
            return Some(Type::Dyn);
        }
        if symbol != 0
            && matches!(
                self.checker
                    .sym(source_frontend::prelude::SymbolId(symbol))
                    .name
                    .as_ref(),
                "ChildProcess"
                    | "ChildProcessWithoutNullStreams"
                    | "ChildProcessByStdio"
                    | "Subprocess"
            )
            && self.standard_child_symbol(symbol)
        {
            return Some(Type::Child);
        }
        if self.standard_console_type(id) {
            return Some(console::sink_type());
        }
        if let Some(ty) = self.standard_byte_type(id) {
            return Some(ty);
        }
        if let Some(ty) = self.data_view_type(id) {
            return Some(ty);
        }
        if let Some(ty) = self.string_decoder_type(id) {
            return Some(ty);
        }
        if self.standard_date_type(id) {
            return Some(Type::Dyn);
        }
        if self.standard_form_data_type(id)
            || self.standard_constructor_value_type(id)
            || self.standard_require_type(id)
            || self.standard_fs_callback_type(id)
        {
            return Some(Type::Dyn);
        }
        if let Some(ty) = self.namespace_value_type(id) {
            return Some(ty);
        }
        if self.declaration_abi && self.declaration_owning_type(id) {
            // Declaration-backed nominal values must short-circuit before
            // local class discovery. Interface-plus-value class facades can
            // otherwise make class_type instantiate their full recursive
            // generic surface before the owning ABI gets a chance to erase
            // the view.
            return Some(Type::Dyn);
        }
        if let Some(ty) = self.class_type(id) {
            return Some(ty);
        }
        if self.declaration_owning_type(id) {
            return Some(Type::Dyn);
        }
        if self.is_regex_type(id) {
            return Some(Type::Regex);
        }
        if self.is_regex_capture_type(id) {
            return Some(self.regex_capture_array());
        }
        if self.ambient_class_constructor_type(id) {
            return Some(Type::Dyn);
        }
        self.aggregate_type(id)
    }

    /// `typeof SomeClass` (or `typeof import("pkg")` for an `export =` class)
    /// where the class exists only as a package declaration. The compiled
    /// program owns no native class for it, so the constructor can only be a
    /// dynamically obtained value (an optional dependency loaded through a
    /// non-literal `import()`); keep it in the owning dynamic slot rather than
    /// projecting its static members into a record.
    fn ambient_class_constructor_type(&mut self, id: TypeId) -> bool {
        let (object, symbol) = {
            let checked = self.checker.ty(id);
            (
                checked.flags.intersects(TypeFlags::OBJECT),
                checked.symbol(),
            )
        };
        if !object
            || self
                .checker
                .get_signatures_of_type(id, source_frontend::prelude::SignatureKind::CONSTRUCT)
                .is_empty()
            || !self
                .checker
                .get_signatures_of_type(id, source_frontend::prelude::SignatureKind::CALL)
                .is_empty()
        {
            return false;
        }
        if symbol.0 == 0 {
            return false;
        }
        let info = self.checker.sym(symbol);
        if !info.flags.intersects(SymbolFlags::CLASS) || info.declarations.is_empty() {
            return false;
        }
        info.declarations.iter().all(|declaration| {
            if declaration.is_nil() {
                return false;
            }
            let file = source_file_info(get_source_file_of_node(*declaration));
            is_declaration(&file.file_name)
                && crate::project::standard_lib_name(&file.file_name).is_none()
        })
    }
    fn owning_rest_call(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let callee = receivers::reference_node(node.expression());
        let name = if callee.kind() == SyntaxKind::PropertyAccessExpression {
            callee.name()
        } else {
            callee
        };
        let symbol = self.symbol(name);
        let native = self
            .bindings
            .get(&symbol)
            .or_else(|| self.module_bindings.get(&symbol))
            .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
            .map(|local| local.r#type.clone())
            .or_else(|| {
                if symbol == 0 {
                    return None;
                }
                let declaration = self
                    .checker
                    .sym(source_frontend::prelude::SymbolId(symbol))
                    .value_declaration;
                let hint = self.declared(declaration)?;
                hint.value_type.clone().or_else(|| hint.function_type())
            });
        if let Some(ty @ Type::Func { .. }) = native
            && parameters::erased_rest(&ty)
            && let Type::Func { ret, .. } = ty
            && *ret == Type::Dyn
        {
            // The implementation ABI owns every possible return tag.
            // The checker declaration may project away undefined (for
            // example typeof JSON.stringify). Retain the native result.
            return true;
        }
        false
    }

    pub(super) fn ty(&mut self, node: Node) -> Result<Type, String> {
        if let Some(ty) = self.inferred_map_new_type(node) {
            return Ok(ty);
        }
        if matches!(
            node.kind(),
            SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
        ) && self.regex_groups_source(node.expression())
        {
            return Ok(Type::Dyn);
        }
        if self.reassigned.missing.contains(&node) {
            return Ok(Type::Dyn);
        }
        if node.kind() == SyntaxKind::Identifier
            && (self.optional_probe_local(node)
                || (!self.rebound_collections.is_empty() && {
                    let symbol = self.symbol(node);
                    self.rebound_collections.contains(&symbol)
                }))
        {
            return Ok(Type::Dyn);
        }
        if parameter_abi::is_javascript(node) || !node.is_nil() {
            let rooted = match node.kind() {
                SyntaxKind::Identifier
                | SyntaxKind::PropertyAccessExpression
                | SyntaxKind::ElementAccessExpression => self.webassembly_rooted(node),
                SyntaxKind::CallExpression | SyntaxKind::NewExpression => {
                    self.webassembly_rooted(node.expression())
                }
                _ => false,
            };
            if rooted {
                return Ok(Type::Dyn);
            }
        }
        // A class prototype is an ordinary object, and what it holds are the
        // live values: a replaced or missing method included.
        if self.class_prototype_owner(node).is_some()
            || (matches!(
                node.kind(),
                SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
            ) && self.class_prototype_source(node.expression()))
            || self.class_prototype_call(node)
        {
            return Ok(Type::Dyn);
        }
        if node.kind() == SyntaxKind::PropertyAccessExpression
            && node.name().text() == "prototype"
            && {
                let ctor = self.checker.get_type_at_location(node.expression());
                (self.standard_constructor_value_type(ctor)
                    && self
                        .checker
                        .sym(self.checker.ty(ctor).symbol())
                        .name
                        .as_ref()
                        == "Uint8ArrayConstructor")
                    || (node.expression().kind() == SyntaxKind::Identifier
                        && node.expression().text() == "Uint8Array"
                        && {
                            let symbol = self.symbol(node.expression());
                            self.primitive_symbol(symbol, "Uint8Array", None)
                        })
            }
        {
            // A Uint8Array constructor's prototype is an ordinary object
            // even when the constructor is read through a property or alias.
            return Ok(Type::Dyn);
        }
        if parameter_abi::is_javascript(node) && !node.is_nil() {
            // `var c = new XMLHttpRequest` in a browser branch: browser-only
            // types have no native value (constructing them throws), so the
            // slot stays dynamic instead of borrowing a builtin class layout.
            let checked = self.checker.get_type_at_location(node);
            if self.browser_only_type(checked) || self.js_constructor_instance_type(checked) {
                return Ok(Type::Dyn);
            }
        }
        if node.kind() == SyntaxKind::ElementAccessExpression {
            let source = self.checker.get_type_at_location(node.expression());
            if self.is_regex_capture_type(source) {
                let key = self
                    .checker
                    .get_type_at_location(node.argument_expression());
                if self
                    .checker
                    .ty(key)
                    .flags
                    .intersects(TypeFlags::NUMBER_LIKE)
                    || self
                        .literal_property_key(node.argument_expression())
                        .is_some_and(|key| key.parse::<f64>().is_ok())
                {
                    return Ok(self.regex_capture_slot());
                }
            }
        }
        if self.owning_rest_call(node) {
            return Ok(Type::Dyn);
        }
        if let Some(ty) = self.raw_json_property_type(node) {
            return Ok(ty);
        }
        if let Some(ty) = self.json_function_type(node) {
            return Ok(ty);
        }
        if let Some(ty) = self.child_projected_type(node) {
            return Ok(ty);
        }
        if self
            .commonjs
            .requires
            .contains_key(&declarations::Key::of(node))
        {
            return Ok(Type::Dyn);
        }
        if let Some(binding) = self.commonjs_binding(node) {
            return Ok(binding.r#type);
        }
        if let Some(ty) = self.json_import_type(node) {
            return Ok(ty);
        }
        if matches!(self.commonjs_import(node), Some((_, None))) {
            return Ok(Type::Dyn);
        }
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            if self.data_bindings.contains(&symbol) {
                return Ok(Type::Dyn);
            }
        }
        if let Some(ty) = self.enum_type(node) {
            return Ok(ty);
        }
        if let Some(ty) = self.projections.get(&declarations::Key::of(node)).cloned() {
            if node.kind() == SyntaxKind::Identifier
                && node.parent().kind() == SyntaxKind::VariableDeclaration
                && node.parent().name() == node
                && matches!(
                    &ty,
                    Type::Record { .. } | Type::Map { .. } | Type::Array { .. }
                )
            {
                let id = self.checker.get_type_at_location(node);
                if !self.declaration_projection(id)
                    && let Some(actual) = self.type_id(id)
                    && actual != ty
                    && self.same_projected_layout(&ty, &actual)
                {
                    return Ok(actual);
                }
            }
            return Ok(ty);
        }
        let id = self.checker.get_type_at_location(node);
        let checked = self.checker.ty(id);
        if checked.flags.intersects(TypeFlags::VOID)
            || (checked.flags.intersects(TypeFlags::UNION)
                && checked.types().iter().all(|arm| {
                    self.checker
                        .ty(*arm)
                        .flags
                        .intersects(TypeFlags::VOID | TypeFlags::UNDEFINED | TypeFlags::NEVER)
                }))
        {
            // A value-level `void | undefined` still has the single runtime
            // value `undefined`. This occurs naturally for `await obj?.run()`:
            // the call contributes void and the skipped optional chain adds
            // undefined. Do not require a synthetic union tag for one unit.
            return Ok(Type::Undefined);
        }
        if checked.flags.intersects(TypeFlags::UNION)
            && checked.types().iter().any(|arm| {
                self.checker
                    .ty(*arm)
                    .flags
                    .intersects(TypeFlags::VOID | TypeFlags::UNDEFINED | TypeFlags::NEVER)
            })
        {
            // A mixed value such as number | void needs an owning slot that
            // can carry both the number and JavaScript undefined. Unit arms
            // have no standalone typed storage, so keep the value in Dyn.
            return Ok(Type::Dyn);
        }
        let represented = self.type_id(id).or_else(|| {
            (node.kind() == SyntaxKind::Identifier)
                .then(|| {
                    let symbol = self.symbol(node);
                    self.bindings
                        .get(&symbol)
                        .or_else(|| self.module_bindings.get(&symbol))
                        .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
                        .map(|local| local.r#type.clone())
                })
                .flatten()
        });
        if let Some(represented) = represented {
            return Ok(represented);
        }
        if node.kind() == SyntaxKind::ArrayLiteralExpression && parameter_abi::is_javascript(node) {
            // JavaScript arrays are owning heterogeneous containers. When the
            // checker synthesizes an element union with no native structural
            // representation (notably a local class constructor combined with
            // a dynamic global constructor), retain the values in the dynamic
            // element ABI instead of rejecting the entire literal. Contextual
            // array targets still take the precise path above.
            return Ok(Type::Array {
                elem: Box::new(Type::Dyn),
            });
        }
        if parameter_abi::is_javascript(node) && !self.declared_global_reference(node) {
            // Unchecked JavaScript owns no static contract: a value whose
            // checker type has no native structure (for example a constructor
            // probed from whichever global object exists, `(global || window
            // || self).Uint8Array || function () {}`) is held faithfully in
            // the owning dynamic slot. TypeScript sources keep the refusal.
            return Ok(Type::Dyn);
        }
        Err({
            if std::env::var_os("JS_RUST_TRACE_UNREPRESENTED").is_some() {
                let checked = self.checker.get_type_at_location(node);
                eprintln!(
                    "js-rust: unrepresented {:?} type {}",
                    node.kind(),
                    self.checker.type_to_string(checked)
                );
            }
            let identifier = if node.kind() == SyntaxKind::Identifier {
                format!("; identifier: {}", node.text())
            } else {
                Default::default()
            };
            self.refuse(
                node,
                &format!("type has no representation in the first native IR subset{identifier}"),
            )
        })
    }
    /// `const err = error as { code?: string }` on an erased value: the
    /// assertion is runtime-transparent and only probes optional properties,
    /// which an Error instance or any other object answers dynamically. Keep
    /// the erased value (and the local's slot) instead of demanding a record.
    pub(super) fn optional_probe_assertion(&mut self, assertion: Node) -> bool {
        if !matches!(
            assertion.kind(),
            SyntaxKind::AsExpression | SyntaxKind::TypeAssertionExpression
        ) {
            return false;
        }
        let mut owner = assertion.parent();
        while owner.kind() == SyntaxKind::ParenthesizedExpression {
            owner = owner.parent();
        }
        if owner.kind() != SyntaxKind::VariableDeclaration
            || !owner.type_().is_nil()
            || owner.name().kind() != SyntaxKind::Identifier
            || primitives::primitive_source(owner.initializer())
                != primitives::primitive_source(assertion)
        {
            return false;
        }
        if self.ty(assertion.expression()).ok() != Some(Type::Dyn) {
            return false;
        }
        let asserted = self.checker.get_type_at_location(assertion);
        if !self
            .checker
            .ty(asserted)
            .flags
            .intersects(TypeFlags::OBJECT)
            || self.checker.is_array_type(asserted)
            || self.checker.is_tuple_type(asserted)
            || !self
                .checker
                .get_signatures_of_type(asserted, source_frontend::prelude::SignatureKind::CALL)
                .is_empty()
        {
            return false;
        }
        let properties = self.checker.get_properties_of_type(asserted).to_vec();
        !properties.is_empty()
            && properties.iter().all(|property| {
                self.checker
                    .sym(*property)
                    .flags
                    .intersects(SymbolFlags::OPTIONAL)
            })
    }

    /// `Set`, `Map`, `Uint8Array`...: an identifier bound only by declaration
    /// files. Constructor and namespace globals have dedicated lowerings, so
    /// the JavaScript Dyn fallback must not turn them into dynamic values.
    fn declared_global_reference(&mut self, node: Node) -> bool {
        if node.kind() != SyntaxKind::Identifier {
            return false;
        }
        let symbol = self.checker.get_symbol_at_location(node, false);
        if symbol.0 == 0 {
            return false;
        }
        let declarations = self.checker.sym(symbol).declarations.clone();
        !declarations.is_empty()
            && declarations.iter().all(|declaration| {
                !declaration.is_nil()
                    && is_declaration(
                        &source_file_info(get_source_file_of_node(*declaration)).file_name,
                    )
            })
    }

    /// The instance type TypeScript synthesizes for a JavaScript constructor
    /// written as `var F = function () { this.x = ... }` (bcrypt-pbkdf's
    /// Blowfish). It has no native class identity: `new F()` constructs
    /// through the function value, so instances stay dynamic.
    pub(super) fn js_constructor_instance_type(&mut self, id: TypeId) -> bool {
        let symbol = self.checker.ty(id).symbol();
        if symbol.0 == 0
            || !self
                .checker
                .get_signatures_of_type(id, source_frontend::prelude::SignatureKind::CALL)
                .is_empty()
        {
            return false;
        }
        let declaration = self.checker.sym(symbol).value_declaration;
        let declaration = if !declaration.is_nil()
            && declaration.kind() == SyntaxKind::FunctionExpression
            && declaration.parent().kind() == SyntaxKind::VariableDeclaration
        {
            declaration.parent()
        } else {
            declaration
        };
        !declaration.is_nil()
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && parameter_abi::is_javascript(declaration)
            && !declaration.initializer().is_nil()
            && primitives::primitive_source(declaration.initializer()).kind()
                == SyntaxKind::FunctionExpression
    }

    /// A type whose symbol is declared only by the DOM/WebWorker libs.
    pub(super) fn browser_only_type(&mut self, id: TypeId) -> bool {
        let symbol = self.checker.ty(id).symbol();
        if symbol.0 == 0 {
            return false;
        }
        let declarations = self.checker.sym(symbol).declarations.clone();
        !declarations.is_empty()
            && declarations.iter().all(|declaration| {
                !declaration.is_nil() && {
                    let file = source_file_info(get_source_file_of_node(*declaration))
                        .file_name
                        .to_string();
                    let base = file.rsplit('/').next().unwrap_or(&file).to_string();
                    base.starts_with("lib.dom") || base.starts_with("lib.webworker")
                }
            })
    }

    /// A reference to a local declared by an `optional_probe_assertion`.
    pub(super) fn optional_probe_local(&mut self, identifier: Node) -> bool {
        let symbol = self.symbol(identifier);
        if symbol == 0 {
            return false;
        }
        let declaration = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .value_declaration;
        if declaration.is_nil()
            || declaration.kind() != SyntaxKind::VariableDeclaration
            || declaration.initializer().is_nil()
        {
            return false;
        }
        let mut initializer = declaration.initializer();
        while initializer.kind() == SyntaxKind::ParenthesizedExpression {
            initializer = initializer.expression();
        }
        self.optional_probe_assertion(initializer)
    }

    /// Whether a JavaScript function returns one of those rebound variables,
    /// whose declared return type the checker gets just as wrong.
    pub(super) fn returns_rebound_collection(&mut self, function: Node) -> bool {
        if !parameter_abi::is_javascript(function)
            || function.body().is_nil()
            || function.body().kind() != SyntaxKind::Block
        {
            return false;
        }
        let mut returns = Vec::new();
        parameter_abi::collect_returns(function.body(), &mut returns);
        returns.into_iter().any(|value| {
            let value = primitives::primitive_source(value);
            if value.is_nil() || value.kind() != SyntaxKind::Identifier {
                return false;
            }
            let symbol = self.symbol(value);
            if symbol == 0 {
                return false;
            }
            let declaration = self
                .checker
                .sym(source_frontend::prelude::SymbolId(symbol))
                .value_declaration;
            !declaration.is_nil()
                && declaration.kind() == SyntaxKind::VariableDeclaration
                && declaration.type_().is_nil()
                && self.javascript_rebound_collection(
                    declaration.parent().parent().parent(),
                    declaration.name(),
                    symbol,
                    declaration.initializer(),
                )
        })
    }

    /// A call of such a function: the caller must not narrow its result.
    pub(super) fn rebound_collection_result_call(&mut self, node: Node) -> bool {
        let node = primitives::primitive_source(node);
        if node.is_nil() || node.kind() != SyntaxKind::CallExpression {
            return false;
        }
        let callee = primitives::primitive_source(node.expression());
        if callee.kind() != SyntaxKind::Identifier {
            return false;
        }
        // Functions nested in a CommonJS wrapper are only known to the checker.
        let symbol = self.symbol(callee);
        if symbol == 0 {
            return false;
        }
        let function = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .value_declaration;
        !function.is_nil()
            && function.kind() == SyntaxKind::FunctionDeclaration
            && self.returns_rebound_collection(function)
    }

    /// Whether a variable initialized with a Set or Map is later assigned
    /// some other kind of value inside `scope`.
    fn javascript_rebound_collection(
        &mut self,
        scope: Node,
        name: Node,
        symbol: u32,
        initializer: Node,
    ) -> bool {
        fn kind(lowerer: &mut Lowerer<'_>, value: Node) -> Option<&'static str> {
            let value = primitives::primitive_source(value);
            if value.is_nil() {
                return None;
            }
            if value.kind() == SyntaxKind::ArrayLiteralExpression {
                return Some("array");
            }
            match lowerer.ty(value) {
                Ok(Type::Array { .. }) => Some("array"),
                Ok(Type::Set { .. }) => Some("set"),
                Ok(Type::Map { .. }) => Some("map"),
                _ => None,
            }
        }
        // Only a constructed collection looks at the assignments.
        let source = primitives::primitive_source(initializer);
        if scope.is_nil()
            || symbol == 0
            || source.is_nil()
            || source.kind() != SyntaxKind::NewExpression
        {
            return false;
        }
        match kind(self, source) {
            Some(initial @ ("set" | "map")) => self
                .syntax
                .assignments(scope, name.text())
                .into_iter()
                .any(|assignment| {
                    self.symbol(primitives::primitive_source(assignment.left())) == symbol
                        && kind(self, assignment.right()).is_some_and(|kind| kind != initial)
                }),
            _ => false,
        }
    }

    /// Number of distinct native kinds (each class, array literals, byte
    /// views) assigned to `symbol` inside `scope` (nested closures included).
    fn javascript_slot_classes(
        &mut self,
        scope: Node,
        name: Node,
        symbol: u32,
        initializer: Node,
    ) -> usize {
        // One native kind per value: each class, an array literal, or a byte
        // view.
        fn kind(lowerer: &mut Lowerer<'_>, value: Node) -> Option<String> {
            let value = primitives::primitive_source(value);
            if value.is_nil() {
                return None;
            }
            if value.kind() == SyntaxKind::ArrayLiteralExpression {
                return Some("[array]".into());
            }
            match lowerer.ty(value) {
                Ok(Type::Object { class_name }) => Some(class_name),
                Ok(Type::Bytes { .. }) => Some("[bytes]".into()),
                _ => None,
            }
        }
        if scope.is_nil() || symbol == 0 {
            return 0;
        }
        let mut classes = HashSet::new();
        if let Some(kind) = kind(self, initializer) {
            classes.insert(kind);
        }
        for assignment in self.syntax.assignments(scope, name.text()) {
            if self.symbol(primitives::primitive_source(assignment.left())) == symbol
                && let Some(kind) = kind(self, assignment.right())
            {
                classes.insert(kind);
            }
        }
        classes.len()
    }

    pub(super) fn storage_type(&mut self, node: Node) -> Result<Type, String> {
        let owner = node.parent();
        if self.reassigned.opened.contains(&owner) {
            return Ok(Type::Dyn);
        }
        if owner.kind() == SyntaxKind::VariableDeclaration
            && owner.type_().is_nil()
            && !self.planned_local_storage.is_empty()
            && parameter_abi::is_javascript(owner)
        {
            let symbol = self.symbol(node);
            if self.planned_local_storage.get(&symbol) == Some(&Type::Dyn) {
                return Ok(Type::Dyn);
            }
        }
        let mut ty = self.storage_type_inner(node)?;
        if let Type::Func {
            params,
            rest: false,
            ..
        } = &mut ty
            && owner.kind() == SyntaxKind::VariableDeclaration
            && owner.parent().flags().intersects(NodeFlags::CONST)
            && parameter_abi::is_javascript(owner)
            && self.declared(owner).is_none()
            && !owner.initializer().is_nil()
        {
            let function = receivers::reference_node(owner.initializer());
            if matches!(
                function.kind(),
                SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
            ) {
                for (param, slot) in receivers::parameters(function).into_iter().zip(params) {
                    let symbol = self.parameter_symbol(param);
                    if symbol != 0
                        && self.js_absence_parameters.contains(&symbol)
                        && param.initializer().is_nil()
                        && param.dot_dot_dot_token().is_nil()
                        && !self.optional_storage(slot)
                    {
                        *slot = self.undefined_storage_type(slot.clone(), param)?;
                    }
                }
            }
        }
        let ty = match self.reassigned.cleared.get(&owner).copied() {
            Some(missing) => self.nullable_storage(node, ty, missing),
            None => ty,
        };
        if node.parent().kind() == SyntaxKind::FunctionDeclaration
            && parameter_abi::is_javascript(node)
            && let Type::Func {
                mut params,
                ret,
                rest,
            } = ty
        {
            for (param, slot) in node.parent().parameters().into_iter().zip(&mut params) {
                let symbol = self.parameter_symbol(param);
                let flag = self.javascript_flag_parameter(param, slot);
                if flag {
                    self.flag_parameters.insert(symbol);
                }
                if flag
                    || (symbol != 0
                        && matches!(slot, Type::Union { .. })
                        && self.js_parameter_types.get(&symbol) == Some(&Type::Dyn))
                {
                    *slot = Type::Dyn;
                }
            }
            // Multiple JSDoc return tags do not provide a single return
            // contract. A local JS function can return the actual values.
            let decl = node.parent();
            let file = source_frontend::prelude::get_source_file_of_node(decl);
            let start = decl.pos().max(0) as usize;
            let end =
                source_frontend::prelude::get_token_pos_of_node(decl, file, false).max(0) as usize;
            let text = source_frontend::prelude::source_file_text(file);
            let ambiguous = text.get(start..end).is_some_and(|comment| {
                comment.rsplit_once("/**").is_some_and(|(_, doc)| {
                    doc.split_whitespace()
                        .filter(|token| matches!(*token, "@returns" | "@return"))
                        .count()
                        > 1
                })
            });
            let ret = if ambiguous || self.returns_rebound_collection(decl) {
                Box::new(Type::Dyn)
            } else {
                ret
            };
            return Ok(Type::Func { params, ret, rest });
        }
        Ok(ty)
    }

    /// `ty` for a variable that is also cleared, whatever its initializer alone
    /// would need.
    pub(super) fn nullable_type(&mut self, ty: Type, missing: TypeFlags) -> Type {
        let mut arms = match ty {
            Type::Dyn => return ty,
            Type::Union { union_id } => self.unions[union_id].arms.clone(),
            other => vec![other],
        };
        if missing.intersects(TypeFlags::NULL) {
            arms.push(Type::Null);
        }
        if missing.intersects(TypeFlags::UNDEFINED) {
            arms.push(Type::Undefined);
        }
        self.intern_union(arms).unwrap_or(Type::Dyn)
    }

    fn nullable_storage(&mut self, node: Node, ty: Type, missing: TypeFlags) -> Type {
        let storage = self.nullable_type(ty.clone(), missing);
        let symbol = self.symbol(node);
        for slot in [
            self.var_types.get_mut(&symbol),
            self.module_vars.get_mut(&symbol),
        ]
        .into_iter()
        .flatten()
        {
            if *slot == ty {
                *slot = storage.clone();
            }
        }
        storage
    }

    fn optional_dictionary_slot(&mut self, binding: Node, initial: Node) -> bool {
        if initial.kind() != SyntaxKind::ElementAccessExpression
            || !self.argument_may_be_absent(initial, &mut HashSet::new())
        {
            return false;
        }
        let source = self.checker.get_type_at_location(initial.expression());
        let Some(Type::Record { shape_id }) = self.type_id(source) else {
            return false;
        };
        let Ok(slot @ (Type::String | Type::F64 | Type::Bool)) = self.ty(binding) else {
            return false;
        };
        self.records[shape_id].index_value.as_ref() == Some(&slot)
    }

    fn storage_type_inner(&mut self, node: Node) -> Result<Type, String> {
        // `let stops = new Set([max]); stops = [...stops]`: the checker keeps
        // calling it a Set, so the slot is erased and reads are not narrowed.
        // The same holds for what a function returning it hands to its caller.
        if node.kind() == SyntaxKind::Identifier
            && node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && parameter_abi::is_javascript(node.parent())
        {
            let symbol = self.symbol(node);
            let constant = node.parent().parent().flags().intersects(NodeFlags::CONST);
            if self.rebound_collection_result_call(node.parent().initializer())
                || (!constant
                    && self.javascript_rebound_collection(
                        node.parent().parent().parent().parent(),
                        node,
                        symbol,
                        node.parent().initializer(),
                    ))
            {
                self.native_dynamic_values.insert(symbol);
                self.rebound_collections.insert(symbol);
                return Ok(Type::Dyn);
            }
        }
        // `const proto = X.prototype` holds the prototype object, which the
        // checker calls an instance of X.
        if node.kind() == SyntaxKind::Identifier
            && node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().name() == node
            && node.parent().type_().is_nil()
            && !node.parent().initializer().is_nil()
        {
            let initializer = primitives::primitive_source(node.parent().initializer());
            if self.class_prototype_owner(initializer).is_some() {
                let symbol = self.symbol(node);
                self.native_dynamic_values.insert(symbol);
                self.rebound_collections.insert(symbol);
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && self.guarded_class_initializer(node.parent())
        {
            return Ok(Type::Dyn);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && parameter_abi::is_javascript(node)
            && !node.parent().initializer().is_nil()
            && self.standard_object(node.parent().initializer())
        {
            return Ok(Type::Dyn);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && (self.empty_object_dictionary(node.parent())
                || self.javascript_prototype_literal(node.parent().initializer()))
        {
            return Ok(Type::Dyn);
        }
        // `const child = spawn(cmd, args, opts)` where JavaScript widened
        // `opts.stdio` to `string[]` and no declared overload matches: the
        // call still produces the native child process.
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && parameter_abi::is_javascript(node.parent())
            && {
                let source = primitives::primitive_source(node.parent().initializer());
                !source.is_nil()
                    && source.kind() == SyntaxKind::CallExpression
                    && self.child_spawn_origin(source.expression())
            }
        {
            return Ok(Type::Child);
        }
        // `const entries = stack.slice(2)` after `Array.isArray(stack)`.
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && self.intersection_receiver_call(node.parent().initializer())
        {
            return Ok(Type::Dyn);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && parameter_abi::is_javascript(node.parent())
            && {
                let source = primitives::primitive_source(node.parent().initializer());
                !source.is_nil()
                    && source.kind() == SyntaxKind::Identifier
                    && source.text() == "arguments"
                    && {
                        // The implicit arguments object has no declaration.
                        let symbol = self.symbol(source);
                        symbol == 0
                            || self
                                .checker
                                .sym(source_frontend::prelude::SymbolId(symbol))
                                .value_declaration
                                .is_nil()
                    }
            }
        {
            // `var self = this, args = arguments` (Babel's _asyncToGenerator):
            // the arguments object is lowered as an array of erased values,
            // not the checker's IArguments record.
            return Ok(Type::Array {
                elem: Box::new(Type::Dyn),
            });
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && !node.parent().initializer().is_nil()
        {
            let mut initializer = node.parent().initializer();
            while initializer.kind() == SyntaxKind::ParenthesizedExpression {
                initializer = initializer.expression();
            }
            if self.optional_probe_assertion(initializer) {
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration {
            let initializer = node.parent().initializer();
            let source = primitives::primitive_source(initializer);
            if node.parent().type_().is_nil() && self.split_with_missing_captures(source) {
                return Ok(self.regex_capture_array());
            }
            // `records.reduce((acc, r) => [...acc, ...], [])` (grpc-js's DNS
            // resolver): TypeScript's JavaScript inference selects the
            // `reduce(cb, initial: T): T` overload for an empty literal seed,
            // so the checker names the element type while the value is the
            // accumulator the literal starts.
            if parameter_abi::is_javascript(node)
                && node.parent().type_().is_nil()
                && !source.is_nil()
                && source.kind() == SyntaxKind::CallExpression
                && source.expression().kind() == SyntaxKind::PropertyAccessExpression
                && matches!(source.expression().name().text(), "reduce" | "reduceRight")
                && source.arguments().len() == 2
                && matches!(
                    primitives::primitive_source(source.arguments().get(1)).kind(),
                    SyntaxKind::ArrayLiteralExpression | SyntaxKind::ObjectLiteralExpression
                )
            {
                return Ok(Type::Dyn);
            }
            if node.parent().type_().is_nil()
                && !source.is_nil()
                && source.kind() == SyntaxKind::CallExpression
                && source.expression().kind() == SyntaxKind::PropertyAccessExpression
                && source.expression().name().text() == "match"
                && source.arguments().len() == 1
                && self.ty(source.arguments().get(0)).ok() == Some(Type::Dyn)
            {
                // An erased pattern may implement Symbol.match and return any
                // JavaScript value, despite the checker's RegExpMatchArray view.
                return Ok(Type::Dyn);
            }
            if !source.is_nil()
                && source.kind() == SyntaxKind::Identifier
                && source.text() == "unescape"
            {
                let symbol = self.symbol(source);
                if self.standard_unescape_symbol(symbol) {
                    return Ok(Type::Dyn);
                }
            }
            if !source.is_nil()
                && source.kind() == SyntaxKind::Identifier
                && source.text() == "RegExp"
            {
                let symbol = self.symbol(source);
                if self.regex_symbol(symbol) {
                    return Ok(Type::Dyn);
                }
            }
            let source_type = (!source.is_nil() && source.kind() == SyntaxKind::Identifier)
                .then(|| self.checker.get_type_at_location(source));
            if !initializer.is_nil()
                && source != initializer
                && source_type
                    .and_then(|source_type| self.namespace_value_type(source_type))
                    .is_some()
            {
                let asserted = self.checker.get_type_at_location(initializer);
                if let Some(Type::Record { shape_id }) = self.type_id(asserted)
                    && self.records[shape_id].index_value.is_some()
                {
                    // `namespace as unknown as Record<string, T>` is a
                    // computed dictionary view over heterogeneous live export
                    // values. Its owner must remain dynamic from the global
                    // planning phase onward; freezing the slot to T would
                    // reject real non-T exports before their key is selected.
                    return Ok(Type::Dyn);
                }
            }
        }
        if let Some(ty) = self.json_import_type(node) {
            return Ok(ty);
        }
        let symbol = self.symbol(node);
        if node.kind() == SyntaxKind::Identifier
            && node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && parameter_abi::is_javascript(node.parent())
            && {
                let initializer = node.parent().initializer();
                // An initialized slot is erased only for function-scoped
                // `var` (concat-stream); `let x = []; x = Buffer.from(x)`
                // keeps its established block-scoped retyping.
                let function_scoped = !node
                    .parent()
                    .parent()
                    .flags()
                    .intersects(NodeFlags::LET | NodeFlags::CONST);
                (initializer.is_nil() || function_scoped)
                    && self.javascript_slot_classes(
                        node.parent().parent().parent().parent(),
                        node,
                        symbol,
                        initializer,
                    ) > 1
            }
        {
            // `let instance; if (sftp) instance = new SFTP(...); else instance
            // = new Channel(...)` (ssh2's server), `buffers = out` then
            // `buffers = [buffers, out]` (ssh2's zlib), or `var strings = []`
            // later `strings = Buffer.concat(strings)` (concat-stream): the checker folds or
            // nests these kinds into one evolving type with no native
            // projection between its views. The slot stays erased.
            return Ok(Type::Dyn);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && parameter_abi::is_javascript(node.parent())
        {
            let initializer = primitives::primitive_source(node.parent().initializer());
            if !initializer.is_nil() && initializer.kind() == SyntaxKind::CallExpression {
                let member = initializer.expression();
                if member.kind() == SyntaxKind::PropertyAccessExpression
                    && member.name().text() == "getOwnPropertyDescriptor"
                    && self.standard_object(member.expression())
                {
                    // The JavaScript result can be undefined, a data
                    // descriptor, or an accessor descriptor. Preserve the
                    // actual value instead of adopting a checker-narrowed
                    // record that assumes fields are always present.
                    self.var_types.insert(symbol, Type::Dyn);
                    self.native_dynamic_values.insert(symbol);
                    return Ok(Type::Dyn);
                }
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration {
            let initializer = node.parent().initializer();
            if !initializer.is_nil()
                && self
                    .error_prototype_owner(primitives::primitive_source(initializer))
                    .is_some()
            {
                // The checker types `Error.prototype` as an error instance, but
                // the value is an ordinary object: reads through the binding
                // must not require an instance.
                self.var_types.insert(symbol, Type::Dyn);
                self.native_dynamic_values.insert(symbol);
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration {
            let initializer = receivers::reference_node(node.parent().initializer());
            if !initializer.is_nil()
                && initializer.kind() == SyntaxKind::ThisKeyword
                && parameter_abi::is_javascript(node)
                && self
                    .instance_this
                    .as_ref()
                    .is_none_or(|local| local.r#type == Type::Dyn)
                && matches!(self.ty(initializer), Ok(Type::Record { .. }))
            {
                // A prototype method may receive a callable as this. A
                // captured alias must retain that identity and its store.
                self.var_types.insert(symbol, Type::Dyn);
                self.native_dynamic_values.insert(symbol);
                return Ok(Type::Dyn);
            }
            if !initializer.is_nil() && initializer.kind() == SyntaxKind::CallExpression {
                let member = receivers::reference_node(initializer.expression());
                if member.kind() == SyntaxKind::PropertyAccessExpression
                    && member.name().text() == "assign"
                    && self.standard_object(member.expression())
                    && let Some(target) = initializer.arguments().into_iter().next()
                    && let Ok(ty @ Type::Object { .. }) = self.ty(target)
                {
                    // Object.assign returns its first argument. Structural
                    // intersection fields are expando views on that owning
                    // instance, not a replacement closed-record allocation.
                    self.var_types.insert(symbol, ty.clone());
                    return Ok(ty);
                }
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration {
            let initializer = receivers::reference_node(node.parent().initializer());
            if !initializer.is_nil()
                && initializer.kind() == SyntaxKind::PropertyAccessExpression
                && initializer.expression().kind() == SyntaxKind::ThisKeyword
                && parameter_abi::is_javascript(node)
                && matches!(self.ty(initializer), Ok(Type::Object { .. }))
                && {
                    let property = self
                        .checker
                        .get_symbol_at_location(initializer.name(), false);
                    property.0 != 0
                        && self
                            .checker
                            .sym(property)
                            .flags
                            .intersects(SymbolFlags::ACCESSOR)
                }
            {
                // A getter reads live state. A local used for an instanceof
                // guard must receive the value before any nominal projection.
                self.var_types.insert(symbol, Type::Dyn);
                self.native_dynamic_values.insert(symbol);
                return Ok(Type::Dyn);
            }
            if !initializer.is_nil()
                && initializer.kind() == SyntaxKind::PropertyAccessExpression
                && initializer.expression().kind() == SyntaxKind::ThisKeyword
                && parameter_abi::is_javascript(node)
                && let Some(Type::Object { class_name }) =
                    self.instance_this.as_ref().map(|local| &local.r#type)
                && self.field_type(class_name, initializer.name().text()) == Some(Type::Dyn)
                && matches!(self.ty(initializer), Ok(Type::Array { elem }) if matches!(*elem, Type::Object { .. }))
            {
                // A mutable JS stack may be initialized with one subclass
                // and later contain siblings. Preserve the field's actual
                // array instead of creating a view restricted to the seed.
                let ty = Type::Array {
                    elem: Box::new(Type::Dyn),
                };
                self.var_types.insert(symbol, ty.clone());
                return Ok(ty);
            }
            if !initializer.is_nil()
                && initializer.kind() == SyntaxKind::PropertyAccessExpression
                && initializer.expression().kind() == SyntaxKind::ThisKeyword
                && initializer.name().text() == "constructor"
                && matches!(
                    self.instance_this.as_ref().map(|local| &local.r#type),
                    Some(Type::Object { .. })
                )
            {
                // `constructor` is an ordinary property: an own value or a
                // prototype descriptor can replace the original class value.
                self.var_types.insert(symbol, Type::Dyn);
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration {
            let initializer = node.parent().initializer();
            let member_symbol = if !initializer.is_nil()
                && initializer.kind() == SyntaxKind::PropertyAccessExpression
            {
                self.symbol(initializer.name())
            } else {
                0
            };
            if !initializer.is_nil()
                && initializer.kind() == SyntaxKind::PropertyAccessExpression
                && initializer.name().text() == "splice"
                && initializer.expression().kind() == SyntaxKind::ArrayLiteralExpression
                && initializer.expression().elements().is_empty()
                && self.primitive_symbol(member_symbol, "splice", Some("Array"))
            {
                // An extracted rest-ABI builtin is an erased callable value;
                // retaining the checker's variadic signature would demand a
                // generated closure ABI that the intrinsic does not own.
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && let Some(ty) = self.indexed_initializer_storage(node.parent())?
        {
            self.var_types.insert(symbol, ty.clone());
            return Ok(ty);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && let Some(ty) = self.planned_local_storage.get(&symbol)
        {
            return Ok(ty.clone());
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration {
            let declaration = node.parent();
            let initializer = declaration.initializer();
            if declaration.type_().is_nil()
                && parameter_abi::is_javascript(declaration)
                && !initializer.is_nil()
                && initializer.kind() == SyntaxKind::CallExpression
                && self.ty(initializer).ok() == Some(Type::Dyn)
            {
                // The declaration-name view can already include a later flow
                // fact (for example `if (!value) throw`) in checked JavaScript.
                // It must not replace the owning ABI established by an erased
                // call initializer with that temporary boolean/scalar view.
                self.var_types.insert(symbol, Type::Dyn);
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && let Some(ty) = self.inferred_map_new_type(node.parent().initializer())
        {
            return Ok(ty);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && !node.parent().initializer().is_nil()
            && node.parent().initializer().kind() == SyntaxKind::ArrayLiteralExpression
        {
            let initializer = node.parent().initializer();
            if let Ok(Type::Array { elem }) = self.ty(initializer) {
                let mut arms = vec![(*elem).clone()];
                let mut widened = false;
                for element in initializer.elements() {
                    if element.kind() == SyntaxKind::SpreadElement {
                        widened = false;
                        break;
                    }
                    if let Some(ty) = self.numeric_initializer_type(element) {
                        widened |= ty != *elem;
                        arms.push(ty);
                    }
                }
                if widened && let Some(elem) = self.intern_union(arms) {
                    return Ok(Type::Array {
                        elem: Box::new(elem),
                    });
                }
            }
        }
        if node.parent().kind() == SyntaxKind::Parameter
            && let Some(ty) = self.js_parameter_types.get(&symbol)
        {
            return Ok(ty.clone());
        }
        // Names bound by a JavaScript options pattern whose JSDoc shape a
        // caller contradicts receive the caller's values unchanged.
        if node.parent().kind() == SyntaxKind::BindingElement
            && !self.js_dynamic_patterns.is_empty()
        {
            let mut owner = node.parent();
            while matches!(
                owner.kind(),
                SyntaxKind::BindingElement | SyntaxKind::ObjectBindingPattern
            ) {
                owner = owner.parent();
            }
            if owner.kind() == SyntaxKind::Parameter && self.js_dynamic_patterns.contains(&owner) {
                return Ok(Type::Dyn);
            }
        }
        if self.absence_assignments.contains(&symbol)
            && node.parent().kind() == SyntaxKind::VariableDeclaration
            && self.declared(node.parent()).is_none()
            && !self.data_bindings.contains(&symbol)
        {
            let ty = self.ty(node)?;
            if matches!(ty, Type::F64 | Type::String | Type::Bool) {
                return self.undefined_storage_type(ty, node);
            }
        }
        if let Some(ty) = self.contextual_record_storage.get(&symbol) {
            return Ok(ty.clone());
        }
        if self.data_bindings.contains(&symbol) {
            return Ok(Type::Dyn);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && !node.parent().initializer().is_nil()
            && parameter_abi::is_javascript(node)
            && !node.parent().initializer().is_nil()
        {
            let initial = receivers::reference_node(node.parent().initializer());
            if self.accessor_literal_source(initial, &mut HashSet::new()) {
                self.var_types.insert(symbol, Type::Dyn);
                if node.parent().parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.insert(symbol, Type::Dyn);
                }
                return Ok(Type::Dyn);
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && !node.parent().initializer().is_nil()
            && let Some(ty) =
                self.assigned_function_type(receivers::reference_node(node.parent().initializer()))
        {
            self.var_types.entry(symbol).or_insert(ty.clone());
            if node.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                self.module_vars.entry(symbol).or_insert(ty.clone());
            }
            return Ok(ty);
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && node.parent().type_().is_nil()
            && parameter_abi::is_javascript(node)
        {
            let initial = receivers::reference_node(node.parent().initializer());
            if !initial.is_nil() && initial.kind() == SyntaxKind::Identifier {
                let source = self.symbol(initial);
                let owning = self
                    .bindings
                    .get(&source)
                    .or_else(|| self.module_bindings.get(&source))
                    .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&source)))
                    .map(|local| local.r#type.clone())
                    .or_else(|| self.planned_local_storage.get(&source).cloned())
                    .or_else(|| self.module_vars.get(&source).cloned());
                if owning == Some(Type::Dyn) {
                    // An inferred alias snapshots the complete owning value.
                    // Declaration projections learned from later property
                    // reads must not freeze that cell to one scalar field ABI.
                    self.var_types.entry(symbol).or_insert(Type::Dyn);
                    return Ok(Type::Dyn);
                }
            }
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && let Some(hint) = self.declared(node.parent())
            && hint.class.is_none()
        {
            if hint.reason.is_none()
                && let Some(ty) = &hint.value_type
            {
                return Ok(ty.clone());
            }
            return hint.function_type().ok_or_else(|| {
                self.refuse(
                    node,
                    "public JavaScript function value has no native signature",
                )
            });
        }
        if node.parent().kind() == SyntaxKind::VariableDeclaration
            && !node.parent().initializer().is_nil()
        {
            let declaration = node.parent();
            let raw_initial = declaration.initializer();
            let initial = receivers::reference_node(declaration.initializer());
            if declaration.type_().is_nil()
                && raw_initial.kind() == SyntaxKind::NewExpression
                && let Some(class_name) =
                    self.source_constructed_class_name(raw_initial.expression())
            {
                // The checker can project a destructured CommonJS constructor
                // back to the module namespace record (for example
                // `const { Console } = require("node:console")`). Keep the
                // runtime class identity when reserving the variable cell so
                // constructor lowering does not have to coerce the object into
                // that unrelated record layout.
                let storage = if self.class_may_replace_instance(&class_name) {
                    self.native_dynamic_values.insert(symbol);
                    Type::Dyn
                } else {
                    Type::Object { class_name }
                };
                self.var_types.entry(symbol).or_insert(storage.clone());
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(storage.clone());
                }
                return Ok(storage);
            }
            if declaration.type_().is_nil()
                && let Some(storage) = self.array_concat_result_type(initial)
            {
                self.var_types.entry(symbol).or_insert(storage.clone());
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(storage.clone());
                }
                return Ok(storage);
            }
            if declaration.type_().is_nil()
                && self.bind_intrinsic_value(initial, &mut HashSet::new())
            {
                self.var_types.entry(symbol).or_insert(Type::Dyn);
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(Type::Dyn);
                }
                return Ok(Type::Dyn);
            }
            if declaration.type_().is_nil()
                && self.bytes_named_key_value(initial, &mut HashSet::new())
            {
                self.var_types.entry(symbol).or_insert(Type::Dyn);
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(Type::Dyn);
                }
                return Ok(Type::Dyn);
            }
            if declaration.type_().is_nil()
                && let Some(storage) = self.numeric_initializer_type(initial)
            {
                self.var_types.entry(symbol).or_insert(storage.clone());
                if declaration
                    .parent()
                    .flags()
                    .intersects(NodeFlags::LET | NodeFlags::CONST)
                    && declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile
                {
                    self.module_vars.entry(symbol).or_insert(storage.clone());
                }
                return Ok(storage);
            }
            if declaration.type_().is_nil() && initial.kind() == SyntaxKind::Identifier {
                let source = self.symbol(initial);
                if parameter_abi::is_javascript(declaration) && source != 0 {
                    let owner = self
                        .checker
                        .sym(source_frontend::prelude::SymbolId(source))
                        .value_declaration;
                    if !owner.is_nil()
                        && let Some(ty @ Type::Func { .. }) =
                            self.declared(owner).and_then(|hint| {
                                hint.value_type.clone().or_else(|| hint.function_type())
                            })
                    {
                        self.var_types.entry(symbol).or_insert(ty.clone());
                        if declaration
                            .parent()
                            .flags()
                            .intersects(NodeFlags::LET | NodeFlags::CONST)
                            && declaration.parent().parent().parent().kind()
                                == SyntaxKind::SourceFile
                        {
                            self.module_vars.entry(symbol).or_insert(ty.clone());
                        }
                        return Ok(ty);
                    }
                }
                let storage = self
                    .bindings
                    .get(&source)
                    .or_else(|| self.module_bindings.get(&source))
                    .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&source)))
                    .map(|local| local.r#type.clone())
                    .or_else(|| self.planned_local_storage.get(&source).cloned())
                    .or_else(|| self.module_vars.get(&source).cloned());
                if let Some(storage) = storage
                    && (self.optional_storage(&storage)
                        || parameters::erased_rest(&storage)
                        || matches!(storage, Type::Classval { .. })
                        || storage == Type::Dyn)
                {
                    // Inferred aliases snapshot the represented value,
                    // including erased owning identities such as a class
                    // returned by a JavaScript constructor factory.
                    self.var_types.entry(symbol).or_insert(storage.clone());
                    if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                        self.module_vars.entry(symbol).or_insert(storage.clone());
                    }
                    return Ok(storage);
                }
            }
            if declaration.type_().is_nil()
                && let Some(storage) = self.owning_bind_type(initial)
            {
                self.var_types.entry(symbol).or_insert(storage.clone());
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(storage.clone());
                }
                return Ok(storage);
            }
            if declaration.type_().is_nil()
                && initial.kind() == SyntaxKind::CallExpression
                && self.owning_rest_call(initial)
            {
                // Inferred storage follows the owning call ABI. A checked
                // string projection must not discard a possible undefined
                // return from a public erased callable (including aliases).
                self.var_types.entry(symbol).or_insert(Type::Dyn);
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(Type::Dyn);
                }
                return Ok(Type::Dyn);
            }
            if declaration.type_().is_nil()
                && matches!(
                    initial.kind(),
                    SyntaxKind::Identifier
                        | SyntaxKind::PropertyAccessExpression
                        | SyntaxKind::ElementAccessExpression
                        | SyntaxKind::ConditionalExpression
                        | SyntaxKind::CallExpression
                )
                && if matches!(
                    initial.kind(),
                    SyntaxKind::ConditionalExpression | SyntaxKind::CallExpression
                ) {
                    !parameter_abi::is_javascript(declaration)
                } else {
                    parameter_abi::is_javascript(declaration)
                }
                && self.argument_may_be_absent(initial, &mut HashSet::new())
            {
                let ty = self.ty(node)?;
                if matches!(ty, Type::String | Type::F64 | Type::Bool) {
                    let storage = self.undefined_storage_type(ty, initial)?;
                    self.var_types.entry(symbol).or_insert(storage.clone());
                    if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                        self.module_vars.entry(symbol).or_insert(storage.clone());
                    }
                    return Ok(storage);
                }
            }
            if optional_access::is_access(initial)
                && (declaration.type_().is_nil() || self.optional_dictionary_slot(node, initial))
            {
                // An optional index lookup can be absent even when the checker
                // omits undefined under noUncheckedIndexedAccess=false. A scalar
                // annotation on the binding does not establish key presence.
                let value = self.ty(initial)?;
                let storage = self.optional_result_type(value, initial)?;
                self.var_types.entry(symbol).or_insert(storage.clone());
                if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                    self.module_vars.entry(symbol).or_insert(storage.clone());
                }
                return Ok(storage);
            }
            if declaration.type_().is_nil() && initial.kind() == SyntaxKind::ElementAccessExpression
            {
                let source = self.checker.get_type_at_location(initial.expression());
                if let Some(receiver) = self.type_id(source)
                    && self.string_view(&receiver)
                {
                    let storage = self.string_index_type(initial)?;
                    if self.optional_storage(&storage) {
                        self.var_types.entry(symbol).or_insert(storage.clone());
                        if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                            self.module_vars.entry(symbol).or_insert(storage.clone());
                        }
                    }
                    return Ok(storage);
                }
            }
            if matches!(
                initial.kind(),
                SyntaxKind::PropertyAccessExpression | SyntaxKind::ElementAccessExpression
            ) {
                let source = self.checker.get_type_at_location(initial.expression());
                if declaration.type_().is_nil()
                    && initial.kind() == SyntaxKind::PropertyAccessExpression
                    && let Some(Type::Object { class_name }) = self.type_id(source)
                    && let Some(storage @ Type::Union { union_id }) =
                        self.field_type(&class_name, initial.name().text())
                    && self.unions[union_id].arms.contains(&Type::Undefined)
                    && self.unions[union_id]
                        .arms
                        .iter()
                        .any(|arm| matches!(arm, Type::Func { .. }))
                {
                    // A definite-assignment assertion does not initialize a
                    // callback. Snapshot the live field tag as well as its value.
                    self.var_types.insert(symbol, storage.clone());
                    return Ok(storage);
                }
                if declaration.type_().is_nil()
                    && self.standard_callable_type(source).is_none()
                    && matches!(self.type_id(source), Some(Type::Func { .. }))
                {
                    // An expando property can disappear or change through an
                    // alias. Inferred locals keep its owning snapshot tag.
                    self.function_member_key(initial, true)?;
                    self.var_types.entry(symbol).or_insert(Type::Dyn);
                    if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                        self.module_vars.entry(symbol).or_insert(Type::Dyn);
                    }
                    return Ok(Type::Dyn);
                }
                if initial.kind() == SyntaxKind::ElementAccessExpression
                    && self
                        .literal_property_key(initial.argument_expression())
                        .as_deref()
                        != Some("length")
                {
                    let receiver = receivers::reference_node(initial.expression());
                    if declaration.type_().is_nil()
                        && !matches!(
                            initial.argument_expression().kind(),
                            SyntaxKind::NumericLiteral | SyntaxKind::StringLiteral
                        )
                        && let Some(Type::Record { shape_id }) = self.type_id(source)
                        && self.records[shape_id].tuple
                        && let Some(storage) = self.numeric_tuple_result(shape_id)
                    {
                        self.var_types.entry(symbol).or_insert(storage.clone());
                        if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                            self.module_vars.entry(symbol).or_insert(storage.clone());
                        }
                        return Ok(storage);
                    }
                    let name = if receiver.kind() == SyntaxKind::PropertyAccessExpression {
                        receiver.name()
                    } else {
                        receiver
                    };
                    let receiver_symbol = self.symbol(name);
                    let declared =
                        if receiver_symbol != 0 {
                            let source = self.checker.get_type_of_symbol(
                                source_frontend::prelude::SymbolId(receiver_symbol),
                            );
                            self.type_id(source)
                                .and_then(|ty| self.nullable_array_element(&ty))
                        } else {
                            None
                        };
                    let element = declared.or_else(|| {
                        let receiver = self.type_id(source)?;
                        self.nullable_array_element(&receiver)
                            .or_else(|| match receiver {
                                Type::Array { elem } if self.optional_storage(&elem) => Some(*elem),
                                _ => None,
                            })
                    });
                    if let Some(element) = element {
                        // Reserve the owning lookup's undefined arm before
                        // allocating module cells or callback capture layouts.
                        let storage = if declaration.type_().is_nil() {
                            self.undefined_storage_type(element, initial)?
                        } else {
                            self.ty(node)?
                        };
                        if storage == Type::Dyn || self.optional_storage(&storage) {
                            self.var_types.entry(symbol).or_insert(storage.clone());
                            if declaration.parent().parent().parent().kind()
                                == SyntaxKind::SourceFile
                            {
                                self.module_vars.entry(symbol).or_insert(storage.clone());
                            }
                        }
                        return Ok(storage);
                    }
                }
                if let Some(Type::Record { shape_id }) = self.type_id(source)
                    && let Some(value) = self.records[shape_id].index_value.clone()
                {
                    // Reserve the true lookup layout before module storage and
                    // function captures are allocated; checker inference may
                    // omit undefined or narrow after a preceding property write.
                    let storage = if declaration.type_().is_nil()
                        || self.optional_dictionary_slot(node, initial)
                    {
                        self.undefined_storage_type(value, initial)?
                    } else {
                        self.ty(node)?
                    };
                    if storage == Type::Dyn
                        || matches!(storage, Type::Union { union_id } if self.unions[union_id].arms.contains(&Type::Undefined))
                    {
                        self.var_types.entry(symbol).or_insert(storage.clone());
                        if declaration.parent().parent().parent().kind() == SyntaxKind::SourceFile {
                            self.module_vars.entry(symbol).or_insert(storage.clone());
                        }
                    }
                    return Ok(storage);
                }
            }
        }
        // Module inventory fixes the owning cell layout before any body or
        // initializer is lowered. In particular, a heterogeneous CommonJS
        // registry may intentionally use Dyn even when the checker exposes an
        // unrepresentable structural projection. Do not re-infer that cell at
        // its declaration site.
        if let Some(binding) = self.module_bindings.get(&symbol) {
            return Ok(binding.r#type.clone());
        }
        let ty = self.ty(node)?;
        // A fixed contextual signature pads omitted arguments with undefined.
        // Keep the closure's rest vector in immutable bindings so calls and
        // inferred aliases preserve the actual argument count.
        let declaration = node.parent();
        if let Type::Func {
            params,
            ret,
            rest: false,
        } = &ty
            && params
                .last()
                .is_some_and(|slot| *slot == Type::Dyn || self.optional_storage(slot))
            && declaration.kind() == SyntaxKind::VariableDeclaration
            && declaration.parent().flags().intersects(NodeFlags::CONST)
            && !declaration.type_().is_nil()
            && !declaration.initializer().is_nil()
        {
            let function = receivers::reference_node(declaration.initializer());
            if matches!(
                function.kind(),
                SyntaxKind::ArrowFunction | SyntaxKind::FunctionExpression
            ) && let [param] = receivers::parameters(function).as_slice()
                && !param.dot_dot_dot_token().is_nil()
                && param.name().kind() == SyntaxKind::Identifier
                && param.type_().is_nil()
            {
                return Ok(Type::Func {
                    params: vec![Type::Array {
                        elem: Box::new(Type::Dyn),
                    }],
                    ret: ret.clone(),
                    rest: true,
                });
            }
        }
        if matches!(ty, Type::Dyn | Type::Null | Type::Undefined)
            && node.parent().kind() == SyntaxKind::VariableDeclaration
            && !node.parent().initializer().is_nil()
            && (self.file.ends_with(".js")
                || self.file.ends_with(".mjs")
                || self.file.ends_with(".cjs"))
            && node
                .parent()
                .parent()
                .flags()
                .intersects(NodeFlags::LET | NodeFlags::CONST)
        {
            let initial = self
                .checker
                .get_type_at_location(node.parent().initializer());
            if self
                .checker
                .ty(initial)
                .flags
                .intersects(TypeFlags::NULL | TypeFlags::UNDEFINED)
            {
                // An untyped JS unit initializer says nothing about later
                // assignments. Reserve owning value storage before module
                // lowering; initialization still occurs at the source site.
                return Ok(Type::Dyn);
            }
            // An unannotated JavaScript lexical whose checker projection is
            // erased still owns a concrete runtime value. Planning may later
            // replace this with a precise initializer ABI; Dyn is the stable
            // fallback for CommonJS calls and imported JSDoc interfaces.
            return Ok(Type::Dyn);
        }

        if matches!(ty, Type::Null | Type::Undefined)
            && node.parent().kind() == SyntaxKind::Parameter
            && parameter_abi::is_javascript(node)
            && !node.parent().initializer().is_nil()
        {
            let initial = self
                .checker
                .get_type_at_location(node.parent().initializer());
            if self
                .checker
                .ty(initial)
                .flags
                .intersects(TypeFlags::NULL | TypeFlags::UNDEFINED)
            {
                // A JavaScript default only supplies the omitted-argument
                // value; it does not constrain explicitly passed values.
                return Ok(Type::Dyn);
            }
        }

        if matches!(ty, Type::Null | Type::Undefined)
            && matches!(
                node.parent().kind(),
                SyntaxKind::VariableDeclaration | SyntaxKind::Parameter
            )
            && parameter_abi::is_javascript(node)
        {
            // A JavaScript parameter inferred as a unit (the `focused` of a
            // listener registered through an untyped `Set` in tuiuiu) receives
            // whatever its callers pass, as an unchecked binding does.
            // `var undefined = (void 0);` (typedarray) or `var x = null;`:
            // an unchecked JavaScript binding may later hold any value, and a
            // unit has no standalone typed slot; keep it dynamic.
            return Ok(Type::Dyn);
        }
        if matches!(ty, Type::Null | Type::Undefined) {
            return Err(self.refuse(
                node,
                "standalone unit storage outside a union is not ported",
            ));
        }
        Ok(ty)
    }
}
