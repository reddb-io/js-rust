//! Nominal codecs and owning typed views lower through the portable IR ABI.
use super::*;
use source_frontend::prelude::{SymbolId, get_source_file_of_node};
const DATA_VIEW_STORAGE: &str = "\0js-rust.dataview.storage";
pub(super) const TEXT_DECODER_FATAL: &str = "\0js-rust.textDecoder.fatal";
pub(super) const TEXT_DECODER_IGNORE_BOM: &str = "\0js-rust.textDecoder.ignoreBOM";
pub(super) const TEXT_DECODER_HANDLE: &str = "\0js-rust.textDecoder.handle";
pub(super) const TEXT_DECODER_ENCODING: &str = "\0js-rust.textDecoder.encoding";

include!("../text_decoder_labels.rs");

/// The standard typed array constructors with a native element type.
const TYPED_ARRAYS: &[&str] = &[
    "Uint8Array",
    "Int8Array",
    "Uint16Array",
    "Int16Array",
    "Uint32Array",
    "Int32Array",
    "Float32Array",
    "Float64Array",
];

fn typed_array_type(name: &str) -> Type {
    Type::Bytes {
        elem: match name {
            "Float32Array" => "f32",
            "Float64Array" => "f64",
            "Uint16Array" => "u16",
            "Uint32Array" => "u32",
            "Int32Array" => "i32",
            "Int8Array" => "i8",
            "Int16Array" => "i16",
            _ => "u8",
        }
        .into(),
    }
}

pub(super) fn text_decoder_encoding(label: &str) -> Option<f64> {
    lookup_text_decoder_encoding(label)
}
impl Lowerer<'_> {
    pub(super) fn standard_name(&self, symbol: u32, names: &[&str]) -> Option<String> {
        if symbol == 0 {
            return None;
        }
        let symbol = self.checker.sym(SymbolId(symbol));
        if !names.contains(&symbol.name.as_ref()) {
            return None;
        }
        symbol
            .declarations
            .iter()
            .any(|decl| {
                let file = source_file_info(get_source_file_of_node(*decl));
                let path = &file.file_name;
                path.ends_with("lib.dom.d.ts")
                    || path.ends_with("lib.webworker.d.ts")
                    || path.ends_with("lib.es5.d.ts")
                    || path.ends_with("lib.es2021.weakref.d.ts")
                    || (path.contains("@types/node") && path.ends_with("util.d.ts"))
                    || path.ends_with("/@types/node/web-globals/encoding.d.ts")
                    || path.contains("bun-types")
            })
            .then(|| symbol.name.to_string())
    }
    pub(super) fn standard_codec_symbol(&self, symbol: u32) -> Option<String> {
        self.standard_name(symbol, &["TextEncoder", "TextDecoder"])
    }
    pub(super) fn standard_array_buffer_type(&self, id: TypeId) -> bool {
        self.standard_name(self.checker.ty(id).symbol().0, &["ArrayBuffer"])
            .is_some()
    }
    pub(super) fn array_buffer_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let symbol = self.symbol(node.expression());
        if self.standard_name(symbol, &["ArrayBuffer"]).is_none() {
            return Ok(None);
        }
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        if args.len() > 1 {
            return Err(self.refuse(node, "ArrayBuffer accepts at most one byte length"));
        }
        let length = args
            .first()
            .map(|arg| self.expected_expression(*arg, Type::F64))
            .transpose()?
            .unwrap_or(Expr::NumLit {
                value: 0.0,
                spelling: None,
                r#type: Type::F64,
                loc: self.loc(node),
            });
        Ok(Some(Expr::Intrinsic {
            name: "arrayBuffer.new".into(),
            args: vec![length],
            r#type: Type::Dyn,
            loc: self.loc(node),
        }))
    }
    pub(super) fn array_buffer_is_view(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        let constructor_symbol = if callee.kind() == SyntaxKind::PropertyAccessExpression
            && callee.expression().kind() == SyntaxKind::Identifier
        {
            self.symbol(callee.expression())
        } else {
            0
        };
        if callee.kind() != SyntaxKind::PropertyAccessExpression
            || callee.name().text() != "isView"
            || callee.expression().kind() != SyntaxKind::Identifier
            || self
                .standard_name(constructor_symbol, &["ArrayBuffer"])
                .is_none()
        {
            return Ok(None);
        }
        let arguments = node.arguments().into_iter().collect::<Vec<_>>();
        if !matches!(arguments.as_slice(), [argument] if argument.kind() != SyntaxKind::SpreadElement)
        {
            return Err(self.refuse(node, "ArrayBuffer.isView requires exactly one value"));
        }
        let value = self.expression(arguments[0])?;
        let value = self.coerce(value, Type::Dyn, arguments[0])?;
        Ok(Some(Expr::LibCall {
            r#fn: "arrayBuffer.isView".into(),
            args: vec![value],
            r#type: Type::Bool,
            loc: self.loc(node),
        }))
    }
    pub(super) fn data_view_type(&mut self, id: TypeId) -> Option<Type> {
        self.standard_name(self.checker.ty(id).symbol().0, &["DataView"])?;
        Some(Type::Record {
            shape_id: self.data_view_record(),
        })
    }
    /// The one record layout every DataView uses.
    pub(super) fn data_view_record(&mut self) -> usize {
        if let Some(record) = self.records.iter().find(|record| {
            record.fields.len() == 1
                && record.fields[0].name == DATA_VIEW_STORAGE
                && record.fields[0].r#type == Type::bytes()
        }) {
            return record.id;
        }
        let shape_id = self.records.len();
        self.records.push(ir::Record {
            id: shape_id,
            fields: vec![ir::Field {
                name: DATA_VIEW_STORAGE.into(),
                r#type: Type::bytes(),
            }],
            declared_order: vec![DATA_VIEW_STORAGE.into()],
            tuple: false,
            index_value: None,
        });
        shape_id
    }
    pub(super) fn is_data_view(&self, ty: &Type) -> bool {
        matches!(ty, Type::Record { shape_id } if self.records.get(*shape_id).is_some_and(|record| {
            record.fields.len() == 1 && record.fields[0].name == DATA_VIEW_STORAGE
                && record.fields[0].r#type == Type::bytes()
        }))
    }
    pub(super) fn data_view_storage(&self, node: Node, value: Expr) -> Expr {
        let Type::Record { shape_id } = value.ty() else {
            unreachable!()
        };
        Expr::RecordGet {
            obj: Box::new(value),
            shape_id: format!("r{shape_id}"),
            field: DATA_VIEW_STORAGE.into(),
            r#type: Type::bytes(),
            loc: self.loc(node),
        }
    }
    pub(super) fn data_view_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let symbol = self.symbol(node.expression());
        if self.standard_name(symbol, &["DataView"]).is_none() {
            return Ok(None);
        }
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        if !(1..=3).contains(&args.len()) {
            return Err(self.refuse(
                node,
                "DataView requires represented buffer and numeric offsets",
            ));
        }
        let buffer = args[0];
        let projected = buffer.kind() == SyntaxKind::PropertyAccessExpression
            && buffer.name().text() == "buffer";
        let owner = if projected {
            buffer.expression()
        } else {
            buffer
        };
        let source = self.checker.get_type_at_location(owner);
        let direct = !projected
            && self
                .standard_name(self.checker.ty(source).symbol().0, &["ArrayBuffer"])
                .is_some();
        // JavaScript can hand over a destructured `buffer` whose type the
        // checker lost; the runtime view checks the actual ArrayBuffer.
        if !projected && !direct && !parameter_abi::is_javascript(node) {
            return Err(self.refuse(buffer, "DataView requires a represented typed array buffer"));
        }
        if self.standard_buffer_type(source) {
            return Err(self.refuse(owner, "Buffer pool and backing ArrayBuffer are not ported"));
        }
        let view = if projected
            && let Some(owner_type @ Type::Bytes { .. }) = self.standard_byte_type(source)
        {
            let receiver = self.expected_expression(owner, owner_type)?;
            let offsets = args[1..]
                .iter()
                .map(|arg| self.expected_expression(*arg, Type::F64))
                .collect::<Result<Vec<_>, _>>()?;
            self.bytes_operation(node, receiver, "dataViewNew", offsets, Type::bytes())
        } else if direct || parameter_abi::is_javascript(node) {
            // Evaluate the buffer expression exactly once and retain its
            // backing store so the owner and all views share writes.
            let backing = self.expected_expression(buffer, Type::Dyn)?;
            let mut number = |index| match args.get(index) {
                Some(arg) => self.expected_expression(*arg, Type::F64),
                None => Ok(Expr::NumLit {
                    value: 0.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: self.loc(node),
                }),
            };
            let offset = number(1)?;
            let length = number(2)?;
            let has_length = Expr::BoolLit {
                value: args.len() == 3,
                r#type: Type::Bool,
                loc: self.loc(node),
            };
            Expr::LibCall {
                r#fn: "arrayBuffer.u8View".into(),
                args: vec![backing, offset, has_length, length],
                r#type: Type::bytes(),
                loc: self.loc(node),
            }
        } else {
            return Err(self.refuse(
                owner,
                "DataView buffer owner must be a supported typed array",
            ));
        };
        let id = self.checker.get_type_at_location(node);
        let target = self
            .data_view_type(id)
            .ok_or_else(|| self.refuse(node, "DataView result type is not represented"))?;
        Ok(Some(Expr::RecordLit {
            null_prototype: false,
            fields: vec![ir::FieldInit {
                name: DATA_VIEW_STORAGE.into(),
                value: view,
                absent: false,
                overflow: false,
            }],
            r#type: target,
            loc: self.loc(node),
        }))
    }
    fn data_view_get(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let Ok(ty) = self.ty(node.expression()) else {
            return Ok(None);
        };
        if !self.is_data_view(&ty) {
            return Ok(None);
        }
        let name = node.name().text();
        if !matches!(name, "buffer" | "byteOffset" | "byteLength") {
            return Err(self.refuse(node, "DataView property or extracted method is not ported"));
        }
        let receiver = self.expected_expression(node.expression(), ty)?;
        let storage = self.data_view_storage(node, receiver);
        if name == "buffer" {
            return Ok(Some(self.bytes_operation(
                node,
                storage,
                "buffer",
                vec![],
                Type::Dyn,
            )));
        }
        Ok(Some(self.bytes_operation(
            node,
            storage,
            name,
            vec![],
            Type::F64,
        )))
    }
    fn data_view_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let member = node.expression();
        let Ok(ty) = self.ty(member.expression()) else {
            return Ok(None);
        };
        if !self.is_data_view(&ty) {
            return Ok(None);
        }
        let method = member.name().text();
        let portable = if let Some(suffix) = method.strip_prefix("get") {
            format!("dvGet{suffix}")
        } else if let Some(suffix) = method.strip_prefix("set") {
            format!("dvSet{suffix}")
        } else {
            return Err(self.refuse(node, "DataView method is not ported"));
        };
        // The 64-bit accessors exchange bigints rather than numbers.
        let big = matches!(
            method,
            "getBigUint64" | "getBigInt64" | "setBigUint64" | "setBigInt64"
        );
        let (setter, byte) = if big {
            (method.starts_with("set"), false)
        } else if let Some((_, setter, byte)) = ir::data_view_operation(&portable) {
            (setter, byte)
        } else {
            return Err(self.refuse(node, "DataView method is not ported"));
        };
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        let required = if setter { 2 } else { 1 };
        if args.len() < required || args.len() > required + usize::from(!byte) {
            return Err(self.refuse(node, "DataView argument count is not ported"));
        }
        let receiver = self.expected_expression(member.expression(), ty)?;
        let storage = self.data_view_storage(member, receiver);
        let mut values = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            values.push(self.expected_expression(
                *arg,
                if big && index == 1 && setter {
                    Type::Bigint
                } else if index < required {
                    Type::F64
                } else {
                    Type::Bool
                },
            )?);
        }
        Ok(Some(self.bytes_operation(
            node,
            storage,
            &portable,
            values,
            if setter {
                Type::Void
            } else if big {
                Type::Bigint
            } else {
                Type::F64
            },
        )))
    }
    pub(super) fn standard_byte_type(&self, id: TypeId) -> Option<Type> {
        if self.standard_buffer_type(id) {
            // `typeof Buffer` (BufferConstructor) is the constructor value,
            // not a byte view.
            if self.checker.sym(self.checker.ty(id).symbol()).name.as_ref() == "BufferConstructor" {
                return None;
            }
            return Some(Type::bytes());
        }
        let direct = self
            .standard_name(self.checker.ty(id).symbol().0, TYPED_ARRAYS)
            .map(|name| typed_array_type(&name));
        if direct.is_some() {
            return direct;
        }
        if self
            .checker
            .ty(id)
            .flags
            .intersects(TypeFlags::INTERSECTION)
        {
            // Control-flow operations such as Array.isArray can publish a
            // synthetic intersection view over an otherwise declaration-
            // proven Buffer/typed array. The intersection is a checker view,
            // not new storage: retain the unique owning byte constituent.
            let mut byte = None;
            for part in self.checker.ty(id).types() {
                let Some(candidate) = self.standard_byte_type(*part) else {
                    continue;
                };
                if byte.as_ref().is_some_and(|current| current != &candidate) {
                    return None;
                }
                byte = Some(candidate);
            }
            return byte;
        }
        None
    }
    // Use the same identity for direct construction and a chained call
    // on the temporary, including plain JavaScript without DOM typings.
    fn codec_constructor_name(&mut self, node: Node) -> Option<String> {
        let callee = node.expression();
        let symbol = self.symbol(callee);
        if symbol == 0
            && parameter_abi::is_javascript(node)
            && callee.kind() == SyntaxKind::Identifier
            && matches!(callee.text(), "TextEncoder" | "TextDecoder")
        {
            return Some(callee.text().to_string());
        }
        let native = self.native_symbol(callee);
        if let Some((module, member)) = self.native_functions.get(&native)
            && *module == "util"
            && matches!(member.as_str(), "TextEncoder" | "TextDecoder")
        {
            return Some(member.clone());
        }
        self.standard_codec_symbol(symbol)
    }
    pub(super) fn codec_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if self.codec_constructor_name(node).is_some() {
            return self.class_new(node);
        }
        Ok(None)
    }
    /// `Int32Array.of(a, b)` and `Int32Array.from(source[, map[, thisArg]])`
    /// collect their items before converting any of them, so both share the
    /// copy a typed array constructor makes of an erased array.
    pub(super) fn typed_array_static_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let callee = node.expression();
        if callee.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let of = callee.name().text() == "of";
        if !of && callee.name().text() != "from" {
            return Ok(None);
        }
        let symbol = self.symbol(callee.expression());
        let Some(name) = self.standard_name(symbol, TYPED_ARRAYS) else {
            return Ok(None);
        };
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        let spread = args
            .iter()
            .any(|arg| arg.kind() == SyntaxKind::SpreadElement);
        let array = Type::Array {
            elem: Box::new(Type::Dyn),
        };
        let items = if of && spread {
            self.array_spread_elements(node, args, array)?
        } else if of {
            let mut elems = Vec::with_capacity(args.len());
            for arg in args {
                let value = self.expression(arg)?;
                elems.push(self.coerce(value, Type::Dyn, arg)?);
            }
            Expr::ArrayLit {
                elems,
                r#type: array,
                loc: self.loc(node),
            }
        } else {
            // An erased `Uint8Array` value already answers `from`.
            if name == "Uint8Array" || spread || !(1..=3).contains(&args.len()) {
                return Ok(None);
            }
            let mut values = Vec::with_capacity(3);
            for index in 0..3 {
                values.push(match args.get(index) {
                    Some(arg) => {
                        let value = self.expression(*arg)?;
                        self.coerce(value, Type::Dyn, *arg)?
                    }
                    None => {
                        let absent = Expr::UnitLit {
                            unit: "undefined",
                            r#type: Type::Undefined,
                            loc: self.loc(node),
                        };
                        self.coerce(absent, Type::Dyn, node)?
                    }
                });
            }
            Expr::LibCall {
                r#fn: "typedArray.items".into(),
                args: values,
                r#type: Type::Dyn,
                loc: self.loc(node),
            }
        };
        let source = self.coerce(items, Type::Dyn, node)?;
        let absent = Expr::BoolLit {
            value: false,
            r#type: Type::Bool,
            loc: self.loc(node),
        };
        let zero = Expr::NumLit {
            value: 0.0,
            spelling: None,
            r#type: Type::F64,
            loc: self.loc(node),
        };
        Ok(Some(Expr::LibCall {
            r#fn: "bytes.typedFromDyn".into(),
            args: vec![source, absent.clone(), zero.clone(), absent, zero],
            r#type: typed_array_type(&name),
            loc: self.loc(node),
        }))
    }
    pub(super) fn bytes_new(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let symbol = self.symbol(node.expression());
        let Some(name) = self.standard_name(symbol, TYPED_ARRAYS) else {
            return Ok(None);
        };
        let ty = typed_array_type(&name);
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        if name == "Uint8Array" && args.len() == 3 {
            let buffer = primitives::primitive_source(args[0]);
            let offset = primitives::primitive_source(args[1]);
            let length = primitives::primitive_source(args[2]);
            let member = |value: Node, name: &str| {
                (value.kind() == SyntaxKind::PropertyAccessExpression
                    && value.name().text() == name)
                    .then(|| primitives::primitive_source(value.expression()))
            };
            if let (Some(owner), Some(offset_owner), Some(length_owner)) = (
                member(buffer, "buffer"),
                member(offset, "byteOffset"),
                member(length, "byteLength"),
            ) && owner.kind() == SyntaxKind::Identifier
                && offset_owner.kind() == SyntaxKind::Identifier
                && length_owner.kind() == SyntaxKind::Identifier
            {
                let symbol = self.symbol(owner);
                if symbol != 0
                    && self.symbol(offset_owner) == symbol
                    && self.symbol(length_owner) == symbol
                {
                    let source = self
                        .bindings
                        .get(&symbol)
                        .or_else(|| self.module_bindings.get(&symbol))
                        .or_else(|| self.outer.iter().rev().find_map(|scope| scope.get(&symbol)))
                        .map(|local| local.r#type.clone());
                    let source = if source.is_some() {
                        source
                    } else {
                        let checked = self.checker.get_type_at_location(owner);
                        self.standard_byte_type(checked)
                    };
                    // `var c = Buffer.from(...)` keeps an undefined-capable
                    // slot; the checker still proves the byte view.
                    let checked_bytes = {
                        let checked = self.checker.get_type_at_location(owner);
                        self.standard_byte_type(checked) == Some(Type::bytes())
                    };
                    if source == Some(Type::bytes()) || checked_bytes {
                        let receiver = self.expected_expression(owner, Type::bytes())?;
                        return Ok(Some(self.bytes_operation(
                            node,
                            receiver,
                            "windowView",
                            vec![],
                            Type::bytes(),
                        )));
                    }
                }
            }
        }
        if name == "Uint8Array" && (args.len() == 2 || args.len() == 3) {
            let buffer = self.expression(args[0])?;
            let buffer = self.coerce(buffer, Type::Dyn, args[0])?;
            let offset = self.expected_expression(args[1], Type::F64)?;
            let has_length = args.len() == 3;
            let length = if has_length {
                self.expected_expression(args[2], Type::F64)?
            } else {
                Expr::NumLit {
                    value: 0.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: self.loc(node),
                }
            };
            return Ok(Some(Expr::LibCall {
                r#fn: "arrayBuffer.u8View".into(),
                args: vec![
                    buffer,
                    offset,
                    Expr::BoolLit {
                        value: has_length,
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    },
                    length,
                ],
                r#type: Type::bytes(),
                loc: self.loc(node),
            }));
        }
        let array_like = args.len() == 1 && matches!(self.ty(args[0]), Ok(Type::Record { .. }));
        if array_like
            || (name != "Uint8Array"
                && !args.is_empty()
                && args.len() <= 3
                && (args.len() > 1
                    || matches!(self.ty(args[0]), Ok(Type::Dyn | Type::Union { .. }))))
        {
            // `new Int32Array(memory.buffer)`, `new Float64Array(buf, off, n)`
            // and erased array-likes: a view over an ArrayBuffer, a numeric
            // length, or a copy, chosen by the live value.
            // An overloaded API can have a structural declaration while
            // fulfilling with an ArrayBuffer. Let the constructor observe
            // the actual result, including a rejected suspension, before
            // deciding between an alias and an array-like copy.
            let source = if array_like && args[0].kind() == SyntaxKind::AwaitExpression {
                self.terminal_await(args[0], &Type::Dyn)?
            } else {
                let source = self.expression(args[0])?;
                self.coerce(source, Type::Dyn, args[0])?
            };
            let number = |lowerer: &mut Self, index: usize| -> Result<(Expr, Expr), String> {
                Ok(match args.get(index) {
                    Some(arg) => (
                        Expr::BoolLit {
                            value: true,
                            r#type: Type::Bool,
                            loc: lowerer.loc(*arg),
                        },
                        lowerer.expected_expression(*arg, Type::F64)?,
                    ),
                    None => (
                        Expr::BoolLit {
                            value: false,
                            r#type: Type::Bool,
                            loc: lowerer.loc(node),
                        },
                        Expr::NumLit {
                            value: 0.0,
                            spelling: None,
                            r#type: Type::F64,
                            loc: lowerer.loc(node),
                        },
                    ),
                })
            };
            let (has_offset, offset) = number(self, 1)?;
            let (has_length, length) = number(self, 2)?;
            return Ok(Some(Expr::LibCall {
                r#fn: "bytes.typedFromDyn".into(),
                args: vec![source, has_offset, offset, has_length, length],
                r#type: ty,
                loc: self.loc(node),
            }));
        }
        if args.len() > 1 {
            return Err(self.refuse(
                node,
                "typed array buffer views and constructor offsets are not ported",
            ));
        }
        let source = args.first().map(|arg| self.expression(*arg)).transpose()?;
        if parameter_abi::is_javascript(node)
            && let Some(value) = &source
            && matches!(value.ty(), Type::Array { elem } if *elem == Type::Dyn)
        {
            // An initially empty array populated through indexed writes has
            // erased elements. Reuse the array-like copy and numeric conversion.
            let source = self.coerce(source.unwrap(), Type::Dyn, args[0])?;
            let absent = Expr::BoolLit {
                value: false,
                r#type: Type::Bool,
                loc: self.loc(node),
            };
            let zero = Expr::NumLit {
                value: 0.0,
                spelling: None,
                r#type: Type::F64,
                loc: self.loc(node),
            };
            return Ok(Some(Expr::LibCall {
                r#fn: "bytes.typedFromDyn".into(),
                args: vec![source, absent.clone(), zero.clone(), absent, zero],
                r#type: ty,
                loc: self.loc(node),
            }));
        }
        if name == "Uint8Array"
            && source
                .as_ref()
                .is_some_and(|source| matches!(source.ty(), Type::Dyn | Type::Union { .. }))
        {
            let source = source.unwrap();
            let source = self.coerce(source, Type::Dyn, args[0])?;
            return Ok(Some(Expr::LibCall {
                r#fn: "bytes.fromDyn".into(),
                args: vec![source],
                r#type: Type::bytes(),
                loc: self.loc(node),
            }));
        }
        let source = source
            .map(|source| {
                if matches!(source.ty(), Type::Bytes { .. }) && source.ty() != ty {
                    Ok(self.bytes_operation(
                        node,
                        source,
                        "toArray",
                        vec![],
                        Type::Array {
                            elem: Box::new(Type::F64),
                        },
                    ))
                } else if source.ty() != Type::F64 && self.numeric_operand_domain(&source.ty()) {
                    self.strict_number_primitive(source, node)
                } else {
                    Ok(source)
                }
            })
            .transpose()?;
        if source.as_ref().is_some_and(|s| {
            s.ty() != Type::F64
                && !matches!(s.ty(), Type::Bytes { .. })
                && s.ty()
                    != (Type::Array {
                        elem: Box::new(Type::F64),
                    })
        }) {
            let source_type = source.as_ref().map(Expr::ty).unwrap();
            return Err(self.refuse(
                node,
                &format!(
                    "typed array constructor requires length, numeric array or represented typed bytes; got {source_type:?}"
                ),
            ));
        }
        Ok(Some(Expr::BytesNew {
            source: source.map(Box::new),
            r#type: ty,
            loc: self.loc(node),
        }))
    }
    /// A fixed-length view created with a literal size cannot grow. A
    /// non-null assertion on a known miss still produces undefined.
    pub(super) fn asserted_bytes_index_misses(&mut self, node: Node) -> bool {
        let assertion = receivers::reference_node(node);
        if assertion.kind() != SyntaxKind::NonNullExpression {
            return false;
        }
        let access = primitives::primitive_source(assertion);
        if access.kind() != SyntaxKind::ElementAccessExpression {
            return false;
        }
        let index = primitives::primitive_source(access.argument_expression());
        if index.kind() != SyntaxKind::NumericLiteral {
            return false;
        }
        let mut source = primitives::primitive_source(access.expression());
        if source.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(source);
            let Some(initializer) = self.const_initializer(symbol) else {
                return false;
            };
            source = initializer;
        }
        if source.kind() != SyntaxKind::NewExpression {
            return false;
        }
        let constructor = self.symbol(source.expression());
        if self.standard_name(constructor, TYPED_ARRAYS).is_none() {
            return false;
        }
        let number =
            |n: Node| source_frontend::jsnum::from_string(&n.text().replace('_', "")).value();
        let args = source.arguments().into_iter().collect::<Vec<_>>();
        match args.as_slice() {
            [] => true,
            [size] if size.kind() == SyntaxKind::NumericLiteral => number(index) >= number(*size),
            _ => false,
        }
    }

    // The portable byte get traps by design. Source indexing must guard it
    // and retain undefined rather than fabricate a byte or trust checker bounds.
    pub(super) fn bytes_index(&mut self, node: Node, receiver: Expr) -> Result<Expr, String> {
        let assertion = node.parent();
        if assertion.kind() == SyntaxKind::NonNullExpression
            && assertion.parent().kind() == SyntaxKind::VariableDeclaration
            && self.asserted_bytes_index_misses(assertion)
        {
            let symbol = self.symbol(assertion.parent().name());
            if self
                .module_bindings
                .get(&symbol)
                .is_some_and(|binding| binding.r#type == Type::F64)
            {
                return Err(self.refuse(
                    assertion,
                    "module binding layout differs from the undefined typed array element",
                ));
            }
        }
        let index = self.expression(node.argument_expression())?;
        self.bytes_index_value(node, receiver, index)
    }
    pub(super) fn nullable_bytes_index(
        &mut self,
        node: Node,
        receiver: Expr,
    ) -> Result<Option<Expr>, String> {
        let Type::Union { union_id } = receiver.ty() else {
            return Ok(None);
        };
        let arms = self.unions[union_id].arms.clone();
        if arms
            .iter()
            .filter(|arm| matches!(arm, Type::Bytes { .. }))
            .count()
            != 1
            || !arms
                .iter()
                .all(|arm| matches!(arm, Type::Bytes { .. } | Type::Null | Type::Undefined))
        {
            return Ok(None);
        }
        let index = self.expression(node.argument_expression())?;
        let index = self.bytes_numeric_index(node, index)?;
        let result = self.intern_union(vec![Type::F64, Type::Undefined]).unwrap();
        let mut helper = helpers::Helper::new(
            "nullable_bytes_index",
            vec![receiver.ty(), Type::F64],
            result.clone(),
            self.loc(node),
        );
        let source = helper.param(0);
        let key = helper.param(1);
        for (tag, arm) in arms.iter().enumerate() {
            let value = if matches!(arm, Type::Bytes { .. }) {
                let bytes = Expr::UnionNarrow {
                    union_id: format!("u{union_id}"),
                    tag,
                    value: Box::new(helper.read(&source)),
                    r#type: arm.clone(),
                    loc: helper.loc(),
                };
                self.bytes_index_value(node, bytes, helper.read(&key))?
            } else {
                let unit = Expr::UnitLit {
                    unit: if *arm == Type::Null {
                        "null"
                    } else {
                        "undefined"
                    },
                    r#type: arm.clone(),
                    loc: helper.loc(),
                };
                let unit = self.coerce(unit, Type::Dyn, node)?;
                let property = Expr::ToString {
                    operand: Box::new(helper.read(&key)),
                    r#type: Type::String,
                    loc: helper.loc(),
                };
                let read = self.dynamic_get(node, unit, property);
                self.coerce(read, result.clone(), node)?
            };
            let ret = Stmt::Return {
                value: Some(value),
                loc: helper.loc(),
            };
            if tag + 1 == arms.len() {
                helper.function.body.push(ret);
            } else {
                helper.function.body.push(Stmt::If {
                    cond: Expr::UnionIsTag {
                        value: Box::new(helper.read(&source)),
                        union_id: format!("u{union_id}"),
                        tag,
                        negated: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    then: vec![ret],
                    else_: None,
                    loc: helper.loc(),
                });
            }
        }
        Ok(Some(Expr::Call {
            callee: self.install_helper(helper.function),
            args: vec![receiver, index],
            r#type: result,
            loc: self.loc(node),
        }))
    }
    pub(super) fn bytes_index_value(
        &mut self,
        node: Node,
        receiver: Expr,
        index: Expr,
    ) -> Result<Expr, String> {
        if let Type::Union { union_id } = index.ty() {
            let arms = self.unions[union_id].arms.clone();
            if arms.len() == 2 && arms.contains(&Type::F64) && arms.contains(&Type::Undefined) {
                let number_tag = arms.iter().position(|arm| *arm == Type::F64).unwrap();
                let mut helper = helpers::Helper::new(
                    "bytes_nullable_key",
                    vec![receiver.ty(), index.ty()],
                    Type::Dyn,
                    self.loc(node),
                );
                let bytes = helper.param(0);
                let key = helper.param(1);
                let number = Expr::UnionNarrow {
                    union_id: format!("u{union_id}"),
                    tag: number_tag,
                    value: Box::new(helper.read(&key)),
                    r#type: Type::F64,
                    loc: helper.loc(),
                };
                let numeric = self.bytes_index_value(node, helper.read(&bytes), number)?;
                let numeric = self.coerce(numeric, Type::Dyn, node)?;
                let source = self.coerce(helper.read(&bytes), Type::Dyn, node)?;
                let property = Expr::StrLit {
                    value: "undefined".into(),
                    r#type: Type::String,
                    loc: helper.loc(),
                };
                let named = self.dynamic_get(node, source, property);
                helper.function.body.push(Stmt::Return {
                    value: Some(Expr::Ternary {
                        cond: Box::new(Expr::UnionIsTag {
                            union_id: format!("u{union_id}"),
                            tag: number_tag,
                            value: Box::new(helper.read(&key)),
                            negated: false,
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        }),
                        then: Box::new(numeric),
                        else_: Box::new(named),
                        r#type: Type::Dyn,
                        loc: helper.loc(),
                    }),
                    loc: helper.loc(),
                });
                return Ok(Expr::Call {
                    callee: self.install_helper(helper.function),
                    args: vec![receiver, index],
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                });
            }
        }
        if index.ty() == Type::Symbol {
            // `bytes[Symbol.toStringTag]`: a symbol key names a TypedArray
            // prototype property, not an element.
            let receiver = self.coerce(receiver, Type::Dyn, node)?;
            let key = self.coerce(index, Type::Dyn, node.argument_expression())?;
            return Ok(self.dynamic_get(node, receiver, key));
        }
        let index = self.bytes_numeric_index(node, index)?;
        let result = self.intern_union(vec![Type::F64, Type::Undefined]).unwrap();
        let mut helper = helpers::Helper::new(
            "bytes_index",
            vec![receiver.ty(), Type::F64],
            result.clone(),
            self.loc(node),
        );
        let bytes = helper.param(0);
        let index_slot = helper.param(1);
        let binary = |op: &str, left, right, r#type| Expr::Bin {
            op: op.into(),
            left: Box::new(left),
            right: Box::new(right),
            r#type,
            loc: helper.loc(),
        };
        let lower = binary(
            ">=",
            helper.read(&index_slot),
            helper.number(0.0),
            Type::Bool,
        );
        let upper = binary(
            "<",
            helper.read(&index_slot),
            self.bytes_operation(node, helper.read(&bytes), "length", vec![], Type::F64),
            Type::Bool,
        );
        let integer = binary(
            "===",
            binary("%", helper.read(&index_slot), helper.number(1.0), Type::F64),
            helper.number(0.0),
            Type::Bool,
        );
        let cond = Expr::Logical {
            op: "&&".into(),
            left: Box::new(Expr::Logical {
                op: "&&".into(),
                left: Box::new(lower),
                right: Box::new(upper),
                r#type: Type::Bool,
                loc: helper.loc(),
            }),
            right: Box::new(integer),
            r#type: Type::Bool,
            loc: helper.loc(),
        };
        let byte = self.bytes_operation(
            node,
            helper.read(&bytes),
            "get",
            vec![helper.read(&index_slot)],
            Type::F64,
        );
        let missing = Expr::UnitLit {
            unit: "undefined",
            r#type: Type::Undefined,
            loc: self.loc(node),
        };
        let value = Expr::Ternary {
            cond: Box::new(cond),
            then: Box::new(self.coerce(byte, result.clone(), node)?),
            else_: Box::new(self.coerce(missing, result.clone(), node)?),
            r#type: result.clone(),
            loc: self.loc(node),
        };
        helper.function.body.push(Stmt::Return {
            value: Some(value),
            loc: self.loc(node),
        });
        let callee = self.install_helper(helper.function);
        Ok(Expr::Call {
            callee,
            args: vec![receiver, index],
            r#type: result,
            loc: self.loc(node),
        })
    }
    fn bytes_numeric_index(&mut self, node: Node, index: Expr) -> Result<Expr, String> {
        if index.ty() == Type::F64 {
            return Ok(index);
        }
        // Numeric expressions can deliberately retain a dynamic ABI when
        // their operands cross a captured/mutable JavaScript boundary.  The
        // checker still proves the element key is a Number, so project it at
        // the byte access rather than rejecting valid typed code or silently
        // accepting an arbitrary dynamic property name.
        if self.ty(node.argument_expression()).ok() == Some(Type::F64) {
            return self.coerce(index, Type::F64, node.argument_expression());
        }
        if index.ty() == Type::Dyn && parameter_abi::is_javascript(node) {
            // Unchecked JavaScript index (`p[k]`, Emscripten heap reads):
            // numbers and canonical numeric strings address the element.
            return Ok(Expr::LibCall {
                r#fn: "dyn.typedArrayNumericIndex".into(),
                args: vec![index],
                r#type: Type::F64,
                loc: self.loc(node.argument_expression()),
            });
        }
        Err(self.refuse(
            node,
            &format!(
                "byte indexing requires a represented numeric key, got {}",
                self.contextual_type_description(&index.ty())
            ),
        ))
    }
    pub(super) fn bytes_operation(
        &self,
        node: Node,
        receiver: Expr,
        method: &str,
        args: Vec<Expr>,
        result: Type,
    ) -> Expr {
        Expr::BytesIntrinsic {
            method: method.into(),
            receiver: Box::new(receiver),
            args,
            r#type: result,
            loc: self.loc(node),
        }
    }
    fn codec_receiver(&mut self, node: Node) -> Option<String> {
        if let Ok(Type::Object { class_name }) = self.ty(node)
            && class_name.starts_with("native_builtin_Text")
        {
            return Some(class_name);
        }
        // JS can erase the checker projection even on a new expression.
        // Only use the standard constructor or an already planned class.
        if !parameter_abi::is_javascript(node) {
            return None;
        }
        if node.kind() == SyntaxKind::NewExpression {
            let name = self.codec_constructor_name(node)?;
            self.codec_class(&name);
            return Some(format!("native_builtin_{name}"));
        }
        if node.kind() == SyntaxKind::Identifier {
            let symbol = self.symbol(node);
            let binding = self
                .bindings
                .get(&symbol)
                .or_else(|| self.module_bindings.get(&symbol))?;
            if let Type::Object { class_name } = &binding.r#type
                && class_name.starts_with("native_builtin_Text")
            {
                return Some(class_name.clone());
            }
        }
        None
    }
    /// `bytes.set(source, offset)` for an array whose elements are erased.
    /// The elements convert after the offset has been evaluated.
    fn erased_array_set(&mut self, node: Node, receiver: Expr, source: Expr, offset: Expr) -> Expr {
        let ty = receiver.ty();
        self.codec_helper(
            node,
            "typed_array_set_erased",
            vec![receiver, source, offset],
            Type::Void,
            |h| {
                let flag = || Expr::BoolLit {
                    value: false,
                    r#type: Type::Bool,
                    loc: h.loc(),
                };
                let zero = || Expr::NumLit {
                    value: 0.0,
                    spelling: None,
                    r#type: Type::F64,
                    loc: h.loc(),
                };
                let converted = Expr::LibCall {
                    r#fn: "bytes.typedFromDyn".into(),
                    args: vec![h.read(&h.param(1)), flag(), zero(), flag(), zero()],
                    r#type: ty.clone(),
                    loc: h.loc(),
                };
                let view = Expr::DynCheck {
                    value: Box::new(h.read(&h.param(1))),
                    r#type: ty.clone(),
                    loc: h.loc(),
                };
                let elements = Expr::Ternary {
                    cond: Box::new(Expr::DynTest {
                        value: Box::new(h.read(&h.param(1))),
                        test: "array".into(),
                        negated: false,
                        r#type: Type::Bool,
                        loc: h.loc(),
                    }),
                    then: Box::new(converted),
                    else_: Box::new(view),
                    r#type: ty.clone(),
                    loc: h.loc(),
                };
                Expr::BytesIntrinsic {
                    method: "setFrom".into(),
                    receiver: Box::new(h.read(&h.param(0))),
                    args: vec![elements, h.read(&h.param(2))],
                    r#type: Type::Void,
                    loc: h.loc(),
                }
            },
        )
    }

    fn codec_helper(
        &mut self,
        node: Node,
        kind: &str,
        args: Vec<Expr>,
        result: Type,
        operation: impl FnOnce(&helpers::Helper) -> Expr,
    ) -> Expr {
        let mut helper = helpers::Helper::new(
            kind,
            args.iter().map(Expr::ty).collect(),
            result.clone(),
            self.loc(node),
        );
        let value = operation(&helper);
        helper.function.body.push(Stmt::Return {
            value: Some(value),
            loc: self.loc(node),
        });
        let callee = self.install_helper(helper.function);
        Expr::Call {
            callee,
            args,
            r#type: result,
            loc: self.loc(node),
        }
    }
    pub(super) fn codec_method_value(
        &mut self,
        node: Node,
        bound_receiver: Option<Type>,
    ) -> Result<Option<Expr>, String> {
        if node.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        let Some(class_name) = self.codec_receiver(node.expression()) else {
            return Ok(None);
        };
        let encoder = class_name.ends_with("TextEncoder");
        if node.name().text() != if encoder { "encode" } else { "decode" }
            || !matches!(bound_receiver, Some(Type::Object { class_name: receiver }) if receiver == class_name)
        {
            return Ok(None);
        }
        // Model an extracted codec method with an explicit receiver slot. The
        // generic Function.bind lowering can then capture that slot and expose
        // the ordinary one-argument callable used by Node libraries.
        let receiver = Type::Object {
            class_name: class_name.clone(),
        };
        let input = if encoder { Type::String } else { Type::bytes() };
        let result = if encoder { Type::bytes() } else { Type::String };
        let mut helper = helpers::Helper::new(
            if encoder {
                "text_encode_method_value"
            } else {
                "text_decode_method_value"
            },
            vec![receiver.clone(), input],
            result.clone(),
            self.loc(node),
        );
        let value = if encoder {
            let encoded = Expr::LibCall {
                r#fn: "buffer.fromStr".into(),
                args: vec![
                    helper.read(&helper.param(1)),
                    Expr::StrLit {
                        value: "utf8".into(),
                        r#type: Type::String,
                        loc: helper.loc(),
                    },
                ],
                r#type: Type::bytes(),
                loc: helper.loc(),
            };
            Expr::BytesNew {
                source: Some(Box::new(encoded)),
                r#type: Type::bytes(),
                loc: helper.loc(),
            }
        } else {
            let field = |name: &str, ty: Type| Expr::DynCheck {
                value: Box::new(Expr::FieldGet {
                    obj: Box::new(helper.read(&helper.param(0))),
                    class_name: class_name.clone(),
                    field: name.into(),
                    r#type: Type::Dyn,
                    loc: helper.loc(),
                }),
                r#type: ty,
                loc: helper.loc(),
            };
            Expr::LibCall {
                r#fn: "text.decodeSelected".into(),
                args: vec![
                    field(TEXT_DECODER_HANDLE, Type::F64),
                    helper.read(&helper.param(1)),
                    Expr::BoolLit {
                        value: false,
                        r#type: Type::Bool,
                        loc: helper.loc(),
                    },
                    field(TEXT_DECODER_FATAL, Type::Bool),
                    field(TEXT_DECODER_ENCODING, Type::F64),
                ],
                r#type: Type::String,
                loc: helper.loc(),
            }
        };
        helper.function.body.push(Stmt::Return {
            value: Some(value),
            loc: helper.loc(),
        });
        let r#type = Type::Func {
            rest: false,
            params: helper
                .function
                .params
                .iter()
                .map(|param| param.r#type.clone())
                .collect(),
            ret: Box::new(result),
        };
        Ok(Some(Expr::Closure {
            fn_name: self.install_helper(helper.function),
            captures: vec![],
            r#type,
            loc: self.loc(node),
        }))
    }
    /// Whether `receiver.name` is a member the Buffer/TypedArray declarations
    /// define (a prototype method or accessor), as opposed to an ordinary
    /// property the program itself stores on the object.
    pub(super) fn bytes_library_member(&mut self, node: Node) -> bool {
        let symbol = self.symbol(node.name());
        if symbol == 0 {
            return false;
        }
        let declarations = self
            .checker
            .sym(source_frontend::prelude::SymbolId(symbol))
            .declarations
            .clone();
        !declarations.is_empty()
            && declarations.iter().all(|declaration| {
                !declaration.is_nil()
                    && source_file_info(source_frontend::prelude::get_source_file_of_node(
                        *declaration,
                    ))
                    .file_name
                    .ends_with(".d.ts")
            })
    }
    pub(super) fn codec_get(&mut self, node: Node) -> Result<Option<Expr>, String> {
        if let Some(value) = self.data_view_get(node)? {
            return Ok(Some(value));
        }
        if let Ok(ty @ Type::Bytes { .. }) = self.ty(node.expression()) {
            if !matches!(
                node.name().text(),
                "length" | "byteLength" | "byteOffset" | "buffer"
            ) {
                if !self.bytes_library_member(node) {
                    // An ordinary own property the program stores on the
                    // object (`buf._pos`): a dynamic read of the typed array.
                    let receiver = self.expression(node.expression())?;
                    let receiver = self.coerce(receiver, Type::Dyn, node.expression())?;
                    let key = Expr::StrLit {
                        value: node.name().text().to_string(),
                        r#type: Type::String,
                        loc: self.loc(node.name()),
                    };
                    return Ok(Some(self.dynamic_get(node, receiver, key)));
                }
                return Err(self.refuse(
                    node,
                    "typed array property or extracted method is not ported",
                ));
            }
            let receiver = self.expected_expression(node.expression(), ty.clone())?;
            if node.name().text() == "buffer" {
                return Ok(Some(self.bytes_operation(
                    node,
                    receiver,
                    "buffer",
                    vec![],
                    Type::Dyn,
                )));
            }
            if node.name().text() == "byteOffset" {
                if ty != Type::bytes() {
                    return Err(self.refuse(node, "floating typed array byteOffset observations require a portable IR offset contract"));
                }
                let source_type = self.checker.get_type_at_location(node.expression());
                // JavaScript re-views a Buffer through its own `.buffer` and
                // `.byteOffset` (ssh2's `new FastBuffer(d.buffer, d.byteOffset,
                // n)`); the native pair always addresses the same bytes, though
                // the offset value is not Node's pool position.
                if self.standard_buffer_type(source_type) && !parameter_abi::is_javascript(node) {
                    return Err(self.refuse(
                        node,
                        "Buffer pool and byteOffset observations are not ported",
                    ));
                }
                return Ok(Some(Expr::LibCall {
                    r#fn: "bytes.offset".into(),
                    args: vec![receiver],
                    r#type: Type::F64,
                    loc: self.loc(node),
                }));
            }
            return Ok(Some(self.bytes_operation(
                node,
                receiver,
                node.name().text(),
                vec![],
                Type::F64,
            )));
        }
        let Some(class_name) = self.codec_receiver(node.expression()) else {
            return Ok(None);
        };
        let receiver = self.expected_expression(
            node.expression(),
            Type::Object {
                class_name: class_name.clone(),
            },
        )?;
        let name = node.name().text();
        if name != "encoding"
            && !(class_name.ends_with("TextDecoder") && matches!(name, "fatal" | "ignoreBOM"))
        {
            return Err(self.refuse(
                node,
                "text codec property or extracted method is not ported",
            ));
        }
        let result = if name == "encoding" {
            Type::String
        } else {
            Type::Bool
        };
        let decoder = class_name.ends_with("TextDecoder");
        Ok(Some(self.codec_helper(
            node,
            &format!("codec_{name}"),
            vec![receiver],
            result.clone(),
            |h| {
                let field = |field: &str, ty: Type| Expr::DynCheck {
                    value: Box::new(Expr::FieldGet {
                        obj: Box::new(h.read(&h.param(0))),
                        class_name: class_name.clone(),
                        field: field.into(),
                        r#type: Type::Dyn,
                        loc: h.loc(),
                    }),
                    r#type: ty,
                    loc: h.loc(),
                };
                match name {
                    "encoding" if decoder => Expr::LibCall {
                        r#fn: "text.encodingName".into(),
                        args: vec![field(TEXT_DECODER_ENCODING, Type::F64)],
                        r#type: result,
                        loc: h.loc(),
                    },
                    "encoding" => Expr::StrLit {
                        value: "utf-8".into(),
                        r#type: result,
                        loc: h.loc(),
                    },
                    "fatal" => field(TEXT_DECODER_FATAL, result),
                    _ => field(TEXT_DECODER_IGNORE_BOM, result),
                }
            },
        )))
    }
    pub(super) fn codec_call(&mut self, node: Node) -> Result<Option<Expr>, String> {
        let member = node.expression();
        if member.kind() != SyntaxKind::PropertyAccessExpression {
            return Ok(None);
        }
        if let Some(value) = self.data_view_call(node)? {
            return Ok(Some(value));
        }
        let method = member.name().text();
        let args = node.arguments().into_iter().collect::<Vec<_>>();
        let checked_receiver = self.checker.get_type_at_location(member.expression());
        let checked_type = self
            .ty(member.expression())
            .ok()
            .or_else(|| self.type_id(checked_receiver));
        if method == "toString"
            && let Some(expected @ Type::Union { union_id }) = checked_type.clone()
        {
            let arms = self.unions[union_id].arms.clone();
            if arms
                .iter()
                .all(|arm| matches!(arm, Type::String | Type::Bytes { .. }))
                && arms.iter().any(|arm| *arm == Type::String)
                && arms.iter().any(|arm| *arm == Type::bytes())
            {
                if args.len() > 1
                    || args
                        .iter()
                        .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
                {
                    return Err(self.refuse(
                        node,
                        "string/Buffer toString accepts at most one represented encoding",
                    ));
                }
                let receiver = self.expected_expression(member.expression(), expected.clone())?;
                let encoding = if let Some(argument) = args.first() {
                    self.expected_expression(*argument, Type::String)?
                } else {
                    Expr::StrLit {
                        value: "utf8".into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    }
                };
                let mut helper = helpers::Helper::new(
                    "string_or_buffer_to_string",
                    vec![expected.clone(), Type::String],
                    Type::String,
                    self.loc(node),
                );
                for (tag, arm) in arms.iter().enumerate() {
                    let narrowed = Expr::UnionNarrow {
                        union_id: format!("u{union_id}"),
                        tag,
                        value: Box::new(helper.read(&helper.param(0))),
                        r#type: arm.clone(),
                        loc: helper.loc(),
                    };
                    let result = if *arm == Type::String {
                        narrowed
                    } else {
                        let is_buffer = Expr::LibCall {
                            r#fn: "buffer.isBuffer".into(),
                            args: vec![self.coerce(narrowed.clone(), Type::Dyn, node)?],
                            r#type: Type::Bool,
                            loc: helper.loc(),
                        };
                        Expr::Ternary {
                            cond: Box::new(is_buffer),
                            then: Box::new(Expr::BytesIntrinsic {
                                method: "toStringVar".into(),
                                receiver: Box::new(narrowed.clone()),
                                args: vec![helper.read(&helper.param(1))],
                                r#type: Type::String,
                                loc: helper.loc(),
                            }),
                            else_: Box::new(Expr::BytesIntrinsic {
                                method: "join".into(),
                                receiver: Box::new(narrowed),
                                args: vec![Expr::StrLit {
                                    value: ",".into(),
                                    r#type: Type::String,
                                    loc: helper.loc(),
                                }],
                                r#type: Type::String,
                                loc: helper.loc(),
                            }),
                            r#type: Type::String,
                            loc: helper.loc(),
                        }
                    };
                    let returned = Stmt::Return {
                        value: Some(result),
                        loc: helper.loc(),
                    };
                    if tag + 1 == arms.len() {
                        helper.function.body.push(returned);
                    } else {
                        helper.function.body.push(Stmt::If {
                            cond: Expr::UnionIsTag {
                                union_id: format!("u{union_id}"),
                                tag,
                                value: Box::new(helper.read(&helper.param(0))),
                                negated: false,
                                r#type: Type::Bool,
                                loc: helper.loc(),
                            },
                            then: vec![returned],
                            else_: None,
                            loc: helper.loc(),
                        });
                    }
                }
                return Ok(Some(Expr::Call {
                    callee: self.install_helper(helper.function),
                    args: vec![receiver, encoding],
                    r#type: Type::String,
                    loc: self.loc(node),
                }));
            }
        }
        if method == "toString"
            && let Some(expected @ Type::Bytes { .. }) = checked_type
        {
            if expected != Type::bytes() {
                return Err(self.refuse(
                    node,
                    "floating typed array toString is not ported; use join",
                ));
            }
            let mut receiver = self.expression(member.expression())?;
            if receiver.ty() != expected {
                receiver = self.coerce(receiver, expected, member.expression())?;
            }
            return self.bytes_string_call(node, receiver).map(Some);
        }
        if let Ok(ty @ Type::Bytes { .. }) = self.ty(member.expression()) {
            let receiver = self.expected_expression(member.expression(), ty.clone())?;
            if method == "equals" && ty == Type::bytes() {
                if args.len() != 1 || args[0].kind() == SyntaxKind::SpreadElement {
                    return Err(self.refuse(
                        node,
                        "Buffer.equals requires exactly one represented byte sequence",
                    ));
                }
                let other = self.expected_expression(args[0], Type::bytes())?;
                return Ok(Some(self.bytes_operation(
                    node,
                    receiver,
                    "equals",
                    vec![other],
                    Type::Bool,
                )));
            }
            if matches!(method, "indexOf" | "lastIndexOf" | "includes")
                && ty == Type::bytes()
                && !args.is_empty()
                && !args
                    .iter()
                    .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
                && (args.len() > 2
                    || !matches!(self.ty(args[0]), Ok(Type::F64 | Type::Bytes { .. }))
                    || args
                        .get(1)
                        .is_some_and(|offset| !matches!(self.ty(*offset), Ok(Type::F64))))
            {
                // Text, an encoding or a value known only at run time.
                let call = Expr::DynInvoke {
                    recv: Box::new(self.coerce(receiver, Type::Dyn, member.expression())?),
                    method: method.into(),
                    callee_name: method.into(),
                    optional: false,
                    args: args
                        .iter()
                        .map(|arg| self.expected_expression(*arg, Type::Dyn))
                        .collect::<Result<Vec<_>, _>>()?,
                    r#type: Type::Dyn,
                    loc: self.loc(node),
                };
                let result = if method == "includes" {
                    Type::Bool
                } else {
                    Type::F64
                };
                return self.coerce(call, result, node).map(Some);
            }
            if matches!(method, "indexOf" | "lastIndexOf" | "includes") && ty == Type::bytes() {
                if !(1..=2).contains(&args.len())
                    || args
                        .iter()
                        .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
                {
                    return Err(self.refuse(
                        node,
                        &format!(
                            "byte {method} requires a numeric search value and optional numeric offset"
                        ),
                    ));
                }
                let byte_needle =
                    matches!(self.ty(args[0]), Ok(Type::Bytes { elem }) if elem == "u8");
                let needle = self.expected_expression(
                    args[0],
                    if byte_needle {
                        Type::bytes()
                    } else {
                        Type::F64
                    },
                )?;
                let offset = if args.len() == 2 {
                    self.expected_expression(args[1], Type::F64)?
                } else {
                    Expr::NumLit {
                        value: if method == "lastIndexOf" {
                            f64::INFINITY
                        } else {
                            0.0
                        },
                        spelling: None,
                        r#type: Type::F64,
                        loc: self.loc(node),
                    }
                };
                let search = Expr::LibCall {
                    r#fn: if byte_needle && method == "lastIndexOf" {
                        "bytes.lastIndexOfBytes"
                    } else if byte_needle {
                        "bytes.indexOfBytes"
                    } else if method == "lastIndexOf" {
                        "bytes.lastIndexOfNumeric"
                    } else {
                        "bytes.indexOfNumeric"
                    }
                    .into(),
                    args: vec![receiver, needle, offset],
                    r#type: Type::F64,
                    loc: self.loc(node),
                };
                return Ok(Some(if method == "includes" {
                    Expr::Bin {
                        op: ">=".into(),
                        left: Box::new(search),
                        right: Box::new(Expr::NumLit {
                            value: 0.0,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        }),
                        r#type: Type::Bool,
                        loc: self.loc(node),
                    }
                } else {
                    search
                }));
            }
            if method == "set"
                && (args.len() == 1 || args.len() == 2)
                && !args
                    .iter()
                    .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
                && let Ok(Type::Record { shape_id }) = self.ty(args[0])
                && self.records[shape_id].tuple
            {
                let fields = self.records[shape_id].fields.clone();
                if fields.iter().any(|field| field.r#type != Type::F64)
                    || (0..fields.len())
                        .any(|index| !fields.iter().any(|f| f.name == index.to_string()))
                {
                    return Err(
                        self.refuse(args[0], "typed array set requires a dense numeric tuple")
                    );
                }
                let tuple = self.expression(args[0])?;
                if tuple.ty() != (Type::Record { shape_id }) {
                    return Err(self.refuse(
                        args[0],
                        "typed array set requires a represented numeric tuple",
                    ));
                }
                let offset = if args.len() == 2 {
                    self.expected_expression(args[1], Type::F64)?
                } else {
                    Expr::NumLit {
                        value: 0.0,
                        spelling: None,
                        r#type: Type::F64,
                        loc: self.loc(node),
                    }
                };
                let result = self.codec_helper(
                    node,
                    "typed_array_set_tuple",
                    vec![receiver, tuple, offset],
                    Type::Void,
                    |h| {
                        let elements = (0..fields.len())
                            .map(|index| Expr::RecordGet {
                                obj: Box::new(h.read(&h.param(1))),
                                shape_id: format!("r{shape_id}"),
                                field: index.to_string(),
                                r#type: Type::F64,
                                loc: h.loc(),
                            })
                            .collect();
                        let array = Expr::ArrayLit {
                            elems: elements,
                            r#type: Type::Array {
                                elem: Box::new(Type::F64),
                            },
                            loc: h.loc(),
                        };
                        let source = Expr::BytesNew {
                            source: Some(Box::new(array)),
                            r#type: ty,
                            loc: h.loc(),
                        };
                        Expr::BytesIntrinsic {
                            method: "setFrom".into(),
                            receiver: Box::new(h.read(&h.param(0))),
                            args: vec![source, h.read(&h.param(2))],
                            r#type: Type::Void,
                            loc: h.loc(),
                        }
                    },
                );
                return Ok(Some(result));
            }
            if method == "hasOwnProperty"
                && args.len() == 1
                && args[0].kind() != SyntaxKind::SpreadElement
            {
                // Element indices and ordinary own properties (`buf._pos`).
                let receiver = self.coerce(receiver, Type::Dyn, member.expression())?;
                let key = self.expected_expression(args[0], Type::Dyn)?;
                return Ok(Some(Expr::LibCall {
                    r#fn: "dyn.hasOwnKey".into(),
                    args: vec![receiver, key],
                    r#type: Type::Bool,
                    loc: self.loc(node),
                }));
            }
            if method == "toString" {
                if ty == Type::bytes() {
                    return self.bytes_string_call(node, receiver).map(Some);
                }
                return Err(self.refuse(
                    node,
                    "floating typed array toString is not ported; use join",
                ));
            }
            let (method, result, values) = match method {
                // Fixed-width unsigned reads share the variable-width
                // operation for their byte order. An omitted offset is 0.
                "readUInt8" | "readUint8" | "readUInt16BE" | "readUint16BE" | "readUInt32BE"
                | "readUint32BE" | "readUInt16LE" | "readUint16LE" | "readUInt32LE"
                | "readUint32LE"
                    if ty == Type::bytes() && args.len() <= 1 =>
                {
                    (
                        if method.ends_with("LE") {
                            "readUIntLE"
                        } else {
                            "readUIntBE"
                        },
                        Type::F64,
                        vec![
                            match args.first() {
                                Some(offset) => self.expected_expression(*offset, Type::F64)?,
                                None => Expr::NumLit {
                                    value: 0.0,
                                    spelling: None,
                                    r#type: Type::F64,
                                    loc: self.loc(node),
                                },
                            },
                            Expr::NumLit {
                                value: if method.contains("32") {
                                    4.0
                                } else if method.contains("16") {
                                    2.0
                                } else {
                                    1.0
                                },
                                spelling: None,
                                r#type: Type::F64,
                                loc: self.loc(node),
                            },
                        ],
                    )
                }
                "readUIntBE" | "readUintBE" | "readUIntLE" | "readUintLE"
                    if ty == Type::bytes() && args.len() == 2 =>
                {
                    (
                        if method.ends_with("LE") {
                            "readUIntLE"
                        } else {
                            "readUIntBE"
                        },
                        Type::F64,
                        args.iter()
                            .map(|a| self.expected_expression(*a, Type::F64))
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                }
                "write" if ty == Type::bytes() && (1..=4).contains(&args.len()) => {
                    if args
                        .iter()
                        .any(|arg| arg.kind() == SyntaxKind::SpreadElement)
                    {
                        return Err(
                            self.refuse(node, "Buffer.write spread arguments are not ported")
                        );
                    }
                    let values = args
                        .iter()
                        .map(|arg| self.expected_expression(*arg, Type::Dyn))
                        .collect::<Result<Vec<_>, _>>()?;
                    ("writeString", Type::F64, values)
                }
                // Signed and floating-point accessors keep their Node names;
                // an omitted offset is 0.
                name if ty == Type::bytes()
                    && crate::ir::buffer_numeric_access(name).is_some_and(|(write, _)| {
                        let required = usize::from(write);
                        (required..=required + 1).contains(&args.len())
                    }) =>
                {
                    let mut values = args
                        .iter()
                        .map(|a| self.expected_expression(*a, Type::F64))
                        .collect::<Result<Vec<_>, _>>()?;
                    let (write, _) = crate::ir::buffer_numeric_access(name).expect("guarded");
                    if values.len() == usize::from(write) {
                        values.push(Expr::NumLit {
                            value: 0.0,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        });
                    }
                    (name, Type::F64, values)
                }
                "readIntBE" | "readIntLE" if ty == Type::bytes() && args.len() == 2 => (
                    method,
                    Type::F64,
                    args.iter()
                        .map(|a| self.expected_expression(*a, Type::F64))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                "writeIntBE" | "writeIntLE" if ty == Type::bytes() && args.len() == 3 => (
                    method,
                    Type::F64,
                    args.iter()
                        .map(|a| self.expected_expression(*a, Type::F64))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                // TCP framing can use either byte order for the same width.
                "writeUInt8" | "writeUint8" | "writeUInt16BE" | "writeUint16BE"
                | "writeUInt32BE" | "writeUint32BE" | "writeUInt16LE" | "writeUint16LE"
                | "writeUInt32LE" | "writeUint32LE"
                    if ty == Type::bytes() && (1..=2).contains(&args.len()) =>
                {
                    (
                        if method.ends_with("LE") {
                            "writeUIntLE"
                        } else {
                            "writeUIntBE"
                        },
                        Type::F64,
                        vec![
                            self.expected_expression(args[0], Type::F64)?,
                            match args.get(1) {
                                Some(offset) => self.expected_expression(*offset, Type::F64)?,
                                None => Expr::NumLit {
                                    value: 0.0,
                                    spelling: None,
                                    r#type: Type::F64,
                                    loc: self.loc(node),
                                },
                            },
                            Expr::NumLit {
                                value: if method.contains("32") {
                                    4.0
                                } else if method.contains("16") {
                                    2.0
                                } else {
                                    1.0
                                },
                                spelling: None,
                                r#type: Type::F64,
                                loc: self.loc(node),
                            },
                        ],
                    )
                }
                // `iv.writeBigUInt64BE(BigInt(mediaSequence), 8)` (Recker's HLS
                // AES-128 IV): BigInt 64-bit writes and reads; an omitted
                // offset is 0.
                "writeBigUInt64BE" | "writeBigUInt64LE" | "writeBigInt64BE" | "writeBigInt64LE"
                | "writeBigUint64BE" | "writeBigUint64LE"
                    if ty == Type::bytes() && (1..=2).contains(&args.len()) =>
                {
                    let canonical = match method {
                        "writeBigUint64BE" => "writeBigUInt64BE",
                        "writeBigUint64LE" => "writeBigUInt64LE",
                        other => other,
                    };
                    let value = self.expected_expression(args[0], Type::Bigint)?;
                    let offset = match args.get(1) {
                        Some(offset) => self.expected_expression(*offset, Type::F64)?,
                        None => Expr::NumLit {
                            value: 0.0,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        },
                    };
                    (canonical, Type::F64, vec![value, offset])
                }
                "readBigUInt64BE" | "readBigUInt64LE" | "readBigInt64BE" | "readBigInt64LE"
                | "readBigUint64BE" | "readBigUint64LE"
                    if ty == Type::bytes() && args.len() <= 1 =>
                {
                    let canonical = match method {
                        "readBigUint64BE" => "readBigUInt64BE",
                        "readBigUint64LE" => "readBigUInt64LE",
                        other => other,
                    };
                    let offset = match args.first() {
                        Some(offset) => self.expected_expression(*offset, Type::F64)?,
                        None => Expr::NumLit {
                            value: 0.0,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        },
                    };
                    (canonical, Type::Bigint, vec![offset])
                }
                "writeUIntBE" | "writeUintBE" | "writeUIntLE" | "writeUintLE"
                    if ty == Type::bytes() && args.len() == 3 =>
                {
                    (
                        if method.ends_with("LE") {
                            "writeUIntLE"
                        } else {
                            "writeUIntBE"
                        },
                        Type::F64,
                        args.iter()
                            .map(|a| self.expected_expression(*a, Type::F64))
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                }
                "copy" if ty == Type::bytes() && (1..=4).contains(&args.len()) => {
                    let mut values = vec![self.expected_expression(args[0], Type::bytes())?];
                    values.extend(
                        args.iter()
                            .skip(1)
                            .map(|argument| self.expected_expression(*argument, Type::F64))
                            .collect::<Result<Vec<_>, _>>()?,
                    );
                    ("copy", Type::F64, values)
                }
                // Buffer.prototype's per-encoding internals (`utf8Write`,
                // `latin1Write`, ...): `write(string, offset, length, enc)`.
                "utf8Write" | "ucs2Write" | "latin1Write" | "asciiWrite" | "hexWrite"
                | "base64Write" | "base64urlWrite"
                    if ty == Type::bytes()
                        && (1..=3).contains(&args.len())
                        && args
                            .iter()
                            .all(|arg| arg.kind() != SyntaxKind::SpreadElement) =>
                {
                    let mut values = args
                        .iter()
                        .map(|arg| self.expected_expression(*arg, Type::Dyn))
                        .collect::<Result<Vec<_>, _>>()?;
                    // An omitted offset is 0 (not undefined, which `write`
                    // would read as "default encoding").
                    if values.len() == 1 {
                        values.push(Expr::DynFrom {
                            value: Box::new(Expr::NumLit {
                                value: 0.0,
                                spelling: None,
                                r#type: Type::F64,
                                loc: self.loc(node),
                            }),
                            r#type: Type::Dyn,
                            loc: self.loc(node),
                        });
                    }
                    if values.len() == 2 {
                        values.push(Expr::DynFrom {
                            value: Box::new(Expr::UnitLit {
                                unit: "undefined",
                                r#type: Type::Undefined,
                                loc: self.loc(node),
                            }),
                            r#type: Type::Dyn,
                            loc: self.loc(node),
                        });
                    }
                    let encoding = match method {
                        "utf8Write" => "utf8",
                        "ucs2Write" => "utf16le",
                        other => other.trim_end_matches("Write"),
                    };
                    values.push(Expr::DynFrom {
                        value: Box::new(Expr::StrLit {
                            value: encoding.into(),
                            r#type: Type::String,
                            loc: self.loc(node),
                        }),
                        r#type: Type::Dyn,
                        loc: self.loc(node),
                    });
                    ("writeString", Type::F64, values)
                }
                "utf8Slice" | "ucs2Slice" | "latin1Slice" | "asciiSlice" | "hexSlice"
                | "base64Slice" | "base64urlSlice"
                    if ty == Type::bytes() && args.len() <= 2 =>
                {
                    let mut values = vec![Expr::StrLit {
                        value: match method {
                            "utf8Slice" => "utf8",
                            "ucs2Slice" => "utf16le",
                            other => other.trim_end_matches("Slice"),
                        }
                        .into(),
                        r#type: Type::String,
                        loc: self.loc(node),
                    }];
                    values.push(if let Some(start) = args.first() {
                        self.expected_expression(*start, Type::F64)?
                    } else {
                        Expr::NumLit {
                            value: 0.0,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        }
                    });
                    values.push(if let Some(end) = args.get(1) {
                        self.expected_expression(*end, Type::F64)?
                    } else {
                        Expr::NumLit {
                            value: f64::MAX,
                            spelling: None,
                            r#type: Type::F64,
                            loc: self.loc(node),
                        }
                    });
                    ("toStringRange", Type::String, values)
                }
                "fill"
                    if ty == Type::bytes()
                        && (1..=3).contains(&args.len())
                        && self.ty(args[0]).ok() == Some(Type::F64) =>
                {
                    // `key.fill(0)` (ssh2's keygen wipes key material): a
                    // numeric byte value with optional offset and end.
                    (
                        "fillNum",
                        ty.clone(),
                        args.iter()
                            .map(|a| self.expected_expression(*a, Type::F64))
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                }
                "copyWithin" if ty == Type::bytes() && (2..=3).contains(&args.len()) => (
                    "copyWithin",
                    ty.clone(),
                    args.iter()
                        .map(|a| self.expected_expression(*a, Type::F64))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                "join" if args.len() <= 1 => (
                    "join",
                    Type::String,
                    vec![if args.is_empty() {
                        Expr::StrLit {
                            value: ",".into(),
                            r#type: Type::String,
                            loc: self.loc(node),
                        }
                    } else {
                        self.expected_expression(args[0], Type::String)?
                    }],
                ),
                "slice" | "subarray" if args.len() <= 2 => (
                    method,
                    ty.clone(),
                    args.iter()
                        .map(|a| self.expected_expression(*a, Type::F64))
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                "set" if args.len() == 1 || args.len() == 2 => {
                    let source = self.expression(args[0])?;
                    let array = Type::Array {
                        elem: Box::new(Type::F64),
                    };
                    if source.ty() == Type::Dyn
                        || (source.ty() != array && matches!(source.ty(), Type::Array { .. }))
                    {
                        let source = self.coerce(source, Type::Dyn, args[0])?;
                        let offset = if args.len() == 2 {
                            self.expected_expression(args[1], Type::F64)?
                        } else {
                            Expr::NumLit {
                                value: 0.0,
                                spelling: None,
                                r#type: Type::F64,
                                loc: self.loc(node),
                            }
                        };
                        return Ok(Some(self.erased_array_set(node, receiver, source, offset)));
                    }
                    let (operation, source) = if source.ty() == array {
                        ("setFromArray", source)
                    } else {
                        ("setFrom", self.coerce(source, ty.clone(), args[0])?)
                    };
                    let mut values = vec![source];
                    if args.len() == 2 {
                        values.push(self.expected_expression(args[1], Type::F64)?);
                    }
                    (operation, Type::Void, values)
                }
                _ => return Err(self.refuse(node, "typed array method/arity is not ported")),
            };
            if method == "slice" && ty == Type::bytes() {
                let mut args = vec![receiver];
                args.extend(values);
                if args.len() == 1 {
                    args.push(Expr::NumLit {
                        value: 0.0,
                        spelling: None,
                        r#type: Type::F64,
                        loc: self.loc(node),
                    });
                }
                if args.len() == 2 {
                    args.push(Expr::NumLit {
                        value: f64::MAX,
                        spelling: None,
                        r#type: Type::F64,
                        loc: self.loc(node),
                    });
                }
                return Ok(Some(Expr::LibCall {
                    r#fn: "bytes.sliceDispatch".into(),
                    args,
                    r#type: result,
                    loc: self.loc(node),
                }));
            }
            return Ok(Some(
                self.bytes_operation(node, receiver, method, values, result),
            ));
        }
        let Some(class_name) = self.codec_receiver(member.expression()) else {
            return Ok(None);
        };
        let encoder = class_name.ends_with("TextEncoder");
        if encoder && method == "encodeInto" && args.len() == 2 {
            let receiver = self.expected_expression(
                member.expression(),
                Type::Object {
                    class_name: class_name.clone(),
                },
            )?;
            let source = self.expected_expression(args[0], Type::String)?;
            let destination = self.expected_expression(args[1], Type::bytes())?;
            return Ok(Some(self.codec_helper(
                node,
                "text_encode_into",
                vec![receiver, source, destination],
                Type::Dyn,
                |h| Expr::LibCall {
                    r#fn: "text.encodeInto".into(),
                    args: vec![h.read(&h.param(1)), h.read(&h.param(2))],
                    r#type: Type::Dyn,
                    loc: h.loc(),
                },
            )));
        }
        if method != if encoder { "encode" } else { "decode" }
            || args.len() > if encoder { 1 } else { 2 }
        {
            return Err(self.refuse(
                node,
                "only encode(string) and default UTF-8 decode(u8 bytes, { stream?: boolean }) are ported",
            ));
        }
        // An input whose type is only known at runtime, or options that are
        // not a literal, use the codec method on the values themselves.
        let first = match args.first() {
            Some(argument) if argument.kind() != SyntaxKind::SpreadElement => {
                self.diagnostic_fork().expression(*argument).ok()
            }
            _ => None,
        };
        let unknown = first.is_some_and(|value| {
            matches!(value.ty(), Type::Dyn | Type::Undefined | Type::Union { .. })
                || (!encoder
                    && matches!(value.ty(), Type::Bytes { .. })
                    && value.ty() != Type::bytes())
        });
        let options = args.get(1).is_some_and(|options| {
            let options = receivers::reference_node(*options);
            options.kind() != SyntaxKind::ObjectLiteralExpression
        });
        if unknown || options {
            let recv = self.expression(member.expression())?;
            let recv = self.coerce(recv, Type::Dyn, member.expression())?;
            let args = self.dynamic_call_arguments(node)?;
            let value = Expr::DynInvoke {
                recv: Box::new(recv),
                callee_name: destructuring::spelled(member),
                method: method.to_string(),
                optional: false,
                args,
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            return self
                .coerce(
                    value,
                    if encoder { Type::bytes() } else { Type::String },
                    node,
                )
                .map(Some);
        }
        let receiver = self.expected_expression(
            member.expression(),
            Type::Object {
                class_name: class_name.clone(),
            },
        )?;
        let fatal = if encoder {
            None
        } else {
            let value = Expr::FieldGet {
                obj: Box::new(receiver.clone()),
                class_name: class_name.clone(),
                field: TEXT_DECODER_FATAL.into(),
                r#type: Type::Dyn,
                loc: self.loc(node),
            };
            Some(self.coerce(value, Type::Bool, node)?)
        };
        let input = if let Some(arg) = args.first() {
            // Preserve evaluation even for an explicit undefined argument.
            let value = self.expression(*arg)?;
            if value.ty() == Type::Undefined {
                return Err(self.refuse(
                    node,
                    "explicit undefined codec arguments require optional input lowering",
                ));
            }
            self.coerce(
                value,
                if encoder { Type::String } else { Type::bytes() },
                *arg,
            )?
        } else if encoder {
            Expr::StrLit {
                value: String::new(),
                r#type: Type::String,
                loc: self.loc(node),
            }
        } else {
            Expr::BytesNew {
                source: None,
                r#type: Type::bytes(),
                loc: self.loc(node),
            }
        };
        let result = if encoder { Type::bytes() } else { Type::String };
        let mut helper_args = vec![receiver, input];
        helper_args.extend(fatal);
        if !encoder {
            let stream = if let Some(options) = args.get(1) {
                let options = receivers::reference_node(*options);
                if options.kind() != SyntaxKind::ObjectLiteralExpression
                    || options.properties().len() != 1
                {
                    return Err(self.refuse(
                        options,
                        "TextDecoder streaming options require a literal { stream: boolean }",
                    ));
                }
                let property = options.properties().get(0);
                let value = primitives::primitive_source(property.initializer());
                if property.kind() != SyntaxKind::PropertyAssignment
                    || self.data_property_name(property.name()).as_deref() != Some("stream")
                    || !matches!(
                        value.kind(),
                        SyntaxKind::TrueKeyword | SyntaxKind::FalseKeyword
                    )
                {
                    return Err(self.refuse(
                        property,
                        "TextDecoder streaming options require a literal { stream: boolean }",
                    ));
                }
                value.kind() == SyntaxKind::TrueKeyword
            } else {
                false
            };
            helper_args.push(Expr::BoolLit {
                value: stream,
                r#type: Type::Bool,
                loc: self.loc(node),
            });
        }
        Ok(Some(self.codec_helper(
            node,
            if encoder {
                "text_encode"
            } else {
                "text_decode"
            },
            helper_args,
            result.clone(),
            |h| {
                let mut args = vec![h.read(&h.param(1))];
                if encoder {
                    args.push(Expr::StrLit {
                        value: "utf8".into(),
                        r#type: Type::String,
                        loc: h.loc(),
                    });
                }
                let value = Expr::LibCall {
                    r#fn: if encoder {
                        "buffer.fromStr"
                    } else {
                        "text.decodeSelected"
                    }
                    .into(),
                    args: if encoder {
                        args
                    } else {
                        vec![
                            Expr::DynCheck {
                                value: Box::new(Expr::FieldGet {
                                    obj: Box::new(h.read(&h.param(0))),
                                    class_name: class_name.clone(),
                                    field: TEXT_DECODER_HANDLE.into(),
                                    r#type: Type::Dyn,
                                    loc: h.loc(),
                                }),
                                r#type: Type::F64,
                                loc: h.loc(),
                            },
                            h.read(&h.param(1)),
                            h.read(&h.param(3)),
                            h.read(&h.param(2)),
                            Expr::DynCheck {
                                value: Box::new(Expr::FieldGet {
                                    obj: Box::new(h.read(&h.param(0))),
                                    class_name: class_name.clone(),
                                    field: TEXT_DECODER_ENCODING.into(),
                                    r#type: Type::Dyn,
                                    loc: h.loc(),
                                }),
                                r#type: Type::F64,
                                loc: h.loc(),
                            },
                        ]
                    },
                    r#type: result,
                    loc: h.loc(),
                };
                if encoder {
                    // The shared IR factory produces a Buffer. TextEncoder
                    // returns an independent, unbranded Uint8Array instead.
                    Expr::BytesNew {
                        source: Some(Box::new(value)),
                        r#type: Type::bytes(),
                        loc: h.loc(),
                    }
                } else {
                    value
                }
            },
        )))
    }
}
