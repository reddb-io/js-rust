// `util.inspect`, `util.format` and the values `console` prints. The runtime
// lays the text out; this file tells it what one value looks like. A value
// whose Node representation is not known here refuses instead of printing
// something else.
type NativeShape = runtime::InspectShape<NativeValue>;
type NativeItem = runtime::InspectItem<NativeValue>;

fn native_inspect_unported(name: &str) -> ! {
    runtime::throw_error_code(format!("js-rust: inspecting {name} is not ported"), "JSR1031")
}

/// The properties of `util.inspect` itself.
fn native_inspect_entries() -> Vec<(runtime::JsString, NativeValue)> {
    const COLORS: &[(&str, f64, f64)] = &[
        ("reset", 0.0, 0.0), ("bold", 1.0, 22.0), ("dim", 2.0, 22.0), ("italic", 3.0, 23.0),
        ("underline", 4.0, 24.0), ("blink", 5.0, 25.0), ("inverse", 7.0, 27.0), ("hidden", 8.0, 28.0),
        ("strikethrough", 9.0, 29.0), ("doubleunderline", 21.0, 24.0),
        ("black", 30.0, 39.0), ("red", 31.0, 39.0), ("green", 32.0, 39.0), ("yellow", 33.0, 39.0),
        ("blue", 34.0, 39.0), ("magenta", 35.0, 39.0), ("cyan", 36.0, 39.0), ("white", 37.0, 39.0),
        ("bgBlack", 40.0, 49.0), ("bgRed", 41.0, 49.0), ("bgGreen", 42.0, 49.0), ("bgYellow", 43.0, 49.0),
        ("bgBlue", 44.0, 49.0), ("bgMagenta", 45.0, 49.0), ("bgCyan", 46.0, 49.0), ("bgWhite", 47.0, 49.0),
        ("framed", 51.0, 54.0), ("overlined", 53.0, 55.0),
        ("gray", 90.0, 39.0), ("redBright", 91.0, 39.0), ("greenBright", 92.0, 39.0), ("yellowBright", 93.0, 39.0),
        ("blueBright", 94.0, 39.0), ("magentaBright", 95.0, 39.0), ("cyanBright", 96.0, 39.0), ("whiteBright", 97.0, 39.0),
        ("bgGray", 100.0, 49.0), ("bgRedBright", 101.0, 49.0), ("bgGreenBright", 102.0, 49.0), ("bgYellowBright", 103.0, 49.0),
        ("bgBlueBright", 104.0, 49.0), ("bgMagentaBright", 105.0, 49.0), ("bgCyanBright", 106.0, 49.0), ("bgWhiteBright", 107.0, 49.0),
    ];
    const ALIASES: &[(&str, &str)] = &[
        ("grey", "gray"), ("blackBright", "gray"), ("bgGrey", "bgGray"), ("bgBlackBright", "bgGray"),
        ("faint", "dim"), ("crossedout", "strikethrough"), ("strikeThrough", "strikethrough"),
        ("crossedOut", "strikethrough"), ("conceal", "hidden"), ("swapColors", "inverse"),
        ("swapcolors", "inverse"), ("doubleUnderline", "doubleunderline"),
    ];
    const STYLES: &[(&str, &str)] = &[
        ("special", "cyan"), ("number", "yellow"), ("bigint", "yellow"), ("boolean", "yellow"),
        ("undefined", "grey"), ("null", "bold"), ("string", "green"), ("symbol", "green"),
        ("date", "magenta"), ("regexp", "red"), ("module", "underline"),
    ];
    let object = |null_prototype, entries| NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }));
    let pair = |open, close| NativeValue::Array(runtime::array_new(vec![
        NativeValue::Number(open), NativeValue::Number(close),
    ]));
    let colors = object(true, COLORS.iter()
        .map(|(name, open, close)| (runtime::string(name), pair(*open, *close)))
        .collect());
    for (alias, name) in ALIASES {
        let value = native_value_get(colors.clone(), runtime::string(name));
        native_define_ordinary_data_descriptor(&colors, &runtime::string(alias), runtime::DataDescriptor {
            value: Some(value), writable: Some(true), enumerable: Some(false), configurable: Some(true),
        });
    }
    let styles = object(true, STYLES.iter()
        .map(|(name, color)| (runtime::string(name), NativeValue::String(runtime::string(color))))
        .collect());
    let custom = NativeValue::Symbol(runtime::symbol_for(&runtime::string("nodejs.util.inspect.custom")));
    let options = native_inspect_option_entries(&runtime::InspectOptions::default());
    vec![
        (runtime::string("custom"), custom),
        (runtime::string("defaultOptions"), object(false, options)),
        (runtime::string("colors"), colors),
        (runtime::string("styles"), styles),
    ]
}

fn native_inspect_option_entries(options: &runtime::InspectOptions) -> Vec<(runtime::JsString, NativeValue)> {
    let flag = NativeValue::Boolean;
    [
        ("showHidden", flag(options.show_hidden)),
        ("depth", options.depth.map_or(NativeValue::Null, NativeValue::Number)),
        ("colors", flag(options.colors)),
        ("customInspect", flag(options.custom)),
        ("showProxy", flag(options.show_proxy)),
        ("maxArrayLength", NativeValue::Number(options.max_array_length)),
        ("maxStringLength", NativeValue::Number(options.max_string_length)),
        ("breakLength", NativeValue::Number(options.break_length)),
        ("compact", match options.compact {
            _ if options.joined => flag(true),
            0.0 => flag(false),
            compact => NativeValue::Number(compact),
        }),
        ("sorted", flag(options.sorted)),
        ("getters", match (options.getters, options.setters) {
            (true, false) => NativeValue::String(runtime::string("get")),
            (false, true) => NativeValue::String(runtime::string("set")),
            (both, _) => flag(both),
        }),
        ("numericSeparator", flag(options.numeric_separator)),
    ]
    .into_iter()
    .map(|(name, value)| (runtime::string(name), value))
    .collect()
}

/// The options in effect without any argument. They can only differ from
/// Node's once `util.inspect` was read as a value.
fn native_inspect_defaults() -> runtime::InspectOptions {
    let options = runtime::InspectOptions::default();
    let store = NATIVE_HOST_PROPERTIES.with(|slots| {
        slots.borrow().iter().find(|(key, _)| *key == ("util", "inspect")).map(|(_, store)| store.clone())
    });
    let defaults = store.and_then(|store| store.with(|data| {
        data.entries.iter().find(|(key, _)| key == "defaultOptions").map(|(_, value)| value.clone())
    }));
    match defaults {
        Some(defaults) => native_inspect_options(&defaults, options),
        None => options,
    }
}

fn native_inspect_options(source: &NativeValue, mut options: runtime::InspectOptions) -> runtime::InspectOptions {
    if let NativeValue::Boolean(hidden) = source {
        options.show_hidden = *hidden;
        return options;
    }
    if !native_value_test(source, "objectInstance") {
        return options;
    }
    let NativeValue::Array(keys) = native_value_keys(source.clone()) else { return options };
    for key in runtime::array_values(&keys) {
        let NativeValue::String(key) = key else { continue };
        let name = key.to_utf8_lossy().to_string();
        let value = native_value_get(source.clone(), key);
        let truthy = native_value_test(&value, "truthy");
        // A limit that is no number compares false with every length.
        let limit = match &value {
            NativeValue::Number(limit) if !limit.is_nan() => *limit,
            _ => f64::INFINITY,
        };
        match name.as_str() {
            "showHidden" => options.show_hidden = truthy,
            "depth" => options.depth = (limit < f64::INFINITY).then_some(limit),
            "colors" => options.colors = truthy,
            "customInspect" => options.custom = truthy,
            "showProxy" => options.show_proxy = truthy,
            "maxArrayLength" => options.max_array_length = limit.max(0.0),
            "maxStringLength" => options.max_string_length = limit.max(0.0),
            "breakLength" => options.break_length = limit,
            "compact" => {
                options.joined = matches!(value, NativeValue::Boolean(true));
                options.compact = if let NativeValue::Number(compact) = value { compact } else { 0.0 };
            }
            "sorted" if native_value_is_function(&value) => {
                native_inspect_unported("with a comparison function for `sorted`")
            }
            "sorted" => options.sorted = truthy,
            "getters" => {
                let only = |kind: &str| matches!(&value, NativeValue::String(text) if text == kind);
                options.getters = truthy && !only("set");
                options.setters = truthy && !only("get");
            }
            "numericSeparator" => options.numeric_separator = truthy,
            _ => {}
        }
    }
    options
}

fn native_inspect_with(value: &NativeValue, settings: runtime::InspectOptions, user: &NativeValue) -> String {
    runtime::inspect_value(
        value,
        settings,
        &|value, options, remaining| native_inspect_shape(value, options, remaining, user),
        &native_value_eq,
    )
}

/// `util.inspect(value, options)`.
fn native_inspect(value: &NativeValue, options: &NativeValue) -> String {
    native_inspect_with(value, native_inspect_options(options, native_inspect_defaults()), options)
}

/// A value as `console.log` prints it: strings stay as they are.
fn native_value_inspect(value: NativeValue) -> String {
    match value {
        NativeValue::String(text) => text.to_utf8_lossy().to_string(),
        value => native_inspect(&value, &NativeValue::Undefined),
    }
}

/// `util.inspect(value, showHidden, depth, colors)`, the older signature,
/// or `util.inspect(value, options)`.
fn native_util_inspect(args: &[NativeValue]) -> String {
    let argument = |index: usize| args.get(index).cloned().unwrap_or(NativeValue::Undefined);
    let mut settings = native_inspect_defaults();
    if args.len() > 2 {
        let legacy = [("depth", argument(2)), ("colors", argument(3))]
            .into_iter()
            .filter(|(_, value)| !matches!(value, NativeValue::Undefined))
            .map(|(name, value)| (runtime::string(name), value))
            .collect();
        let legacy = NativeValue::Object(runtime::Gc::new(NativeMap {
            null_prototype: true,
            symbol_properties: None,
            entries: legacy,
            hash_index: NativeHashIndex::default(),
        }));
        settings = native_inspect_options(&legacy, settings);
    }
    let options = argument(1);
    native_inspect_with(&argument(0), native_inspect_options(&options, settings), &options)
}

fn native_inspect_shape(
    value: &NativeValue,
    options: &runtime::InspectOptions,
    remaining: Option<f64>,
    user: &NativeValue,
) -> NativeShape {
    use runtime::InspectStyle as Style;
    let text = |text: &str, style| NativeShape::Text(text.into(), style);
    match value {
        NativeValue::Undefined => return text("undefined", Style::Undefined),
        NativeValue::Null => return text("null", Style::Null),
        NativeValue::Boolean(value) => return text(if *value { "true" } else { "false" }, Style::Boolean),
        NativeValue::Number(value) => return NativeShape::Number(*value),
        NativeValue::BigInt(value) => {
            return NativeShape::BigInt(runtime::bigint_to_string(value).to_string());
        }
        NativeValue::String(value) => return NativeShape::String(value.clone()),
        NativeValue::Symbol(value) => {
            return text(&runtime::symbol_to_string(value).to_utf8_lossy(), Style::Symbol);
        }
        NativeValue::Proxy(proxy) => {
            let (target, handler) = proxy.with(|proxy| (proxy.target.clone(), proxy.handler.clone()));
            let (Some(target), Some(handler)) = (target, handler) else {
                return text("<Revoked Proxy>", Style::Special);
            };
            if !options.show_proxy {
                return native_inspect_shape(&target, options, remaining, user);
            }
            if remaining.is_some_and(|remaining| remaining < 0.0) {
                return text("Proxy [Array]", Style::Special);
            }
            let mut object = runtime::InspectObject::new(
                "Proxy ".into(),
                vec![NativeItem::Value(target), NativeItem::Value(handler)],
            );
            object.list = true;
            object.properties = 0;
            return NativeShape::Object(object);
        }
        _ => {}
    }
    if options.custom
        && let Some(shape) = native_inspect_custom(value, options, remaining, user)
    {
        return shape;
    }
    native_inspect_object(value, options, remaining)
}

/// Kinds of values that can hold a symbol property of the program.
fn native_inspect_reads_symbols(value: &NativeValue) -> bool {
    matches!(value, NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::Callable(_))
        || native_value_is_instance(value)
        || native_inspect_class(value).is_some()
}

/// The value's own way to print itself: `[util.inspect.custom]`, or the one a
/// builtin object has.
fn native_inspect_custom(
    value: &NativeValue,
    options: &runtime::InspectOptions,
    remaining: Option<f64>,
    user: &NativeValue,
) -> Option<NativeShape> {
    let below = remaining.is_some_and(|remaining| remaining < 0.0);
    if native_value_is_buffer(value) {
        return Some(native_inspect_buffer(value, options, user));
    }
    match value {
        NativeValue::Url(url) if !below => {
            let text = |value: runtime::JsString| NativeValue::String(value);
            let entries = [
                ("href", text(runtime::url_href(url))),
                ("origin", text(runtime::url_origin(url))),
                ("protocol", text(runtime::url_protocol(url))),
                ("username", text(runtime::url_username(url))),
                ("password", text(runtime::url_password(url))),
                ("host", text(runtime::url_host(url))),
                ("hostname", text(runtime::url_hostname(url))),
                ("port", text(runtime::url_port(url))),
                ("pathname", text(runtime::url_pathname(url))),
                ("search", text(runtime::url_search(url))),
                ("searchParams", NativeValue::SearchParams(runtime::url_search_params(url))),
                ("hash", text(runtime::url_hash(url))),
            ]
            .into_iter()
            .map(|(name, value)| (runtime::string(name), value))
            .collect();
            let object = NativeValue::Object(runtime::Gc::new(NativeMap {
                null_prototype: false,
                symbol_properties: None,
                entries,
                hash_index: NativeHashIndex::default(),
            }));
            return Some(NativeShape::Custom(format!("URL {}", native_inspect_with(&object, options.clone(), user))));
        }
        NativeValue::SearchParams(_) if below => {
            return Some(NativeShape::Text("[Object]".into(), runtime::InspectStyle::Special));
        }
        NativeValue::SearchParams(params) => {
            let mut inner = options.clone();
            inner.depth = remaining.map(|remaining| remaining - 1.0);
            let show = |value: runtime::JsString| native_inspect_with(&NativeValue::String(value), inner.clone(), user);
            let output = (0..runtime::search_params_size(params) as usize)
                .map(|index| format!(
                    "{} => {}",
                    show(runtime::search_params_key_at(params, index as f64)),
                    show(runtime::search_params_value_at(params, index as f64)),
                ))
                .collect::<Vec<_>>();
            let length = output.iter().map(|entry| runtime::inspect_length(entry) + 2).sum::<usize>();
            return Some(NativeShape::Custom(if output.is_empty() {
                "URLSearchParams {}".into()
            } else if length as f64 - 2.0 > options.break_length {
                format!("URLSearchParams {{\n  {} }}", output.join(",\n  "))
            } else {
                format!("URLSearchParams {{ {} }}", output.join(", "))
            }));
        }
        _ => {}
    }
    if !native_inspect_reads_symbols(value) {
        return None;
    }
    let key = runtime::symbol_for(&runtime::string("nodejs.util.inspect.custom"));
    let custom = native_value_symbol_get(value.clone(), key);
    if !native_value_is_function(&custom) || matches!(custom, NativeValue::Host("util", "inspect")) {
        return None;
    }
    // The prototype object that holds the method is no instance.
    if let Some(constructor) = native_inspect_own_value(value, "constructor")
        && native_value_is_function(&constructor)
        && native_value_eq(&native_value_get(constructor, runtime::string("prototype")), value)
    {
        return None;
    }
    let mut entries = vec![(
        runtime::string("stylize"),
        NativeValue::Host("util.inspect", if options.colors { "stylizeWithColor" } else { "stylizeNoColor" }),
    )];
    entries.extend(native_inspect_option_entries(options));
    if native_value_test(user, "objectInstance")
        && let NativeValue::Array(keys) = native_value_keys(user.clone())
    {
        for key in runtime::array_values(&keys) {
            let NativeValue::String(key) = key else { continue };
            if !entries.iter().any(|(name, _)| *name == key) {
                let value = native_value_get(user.clone(), key.clone());
                entries.push((key, value));
            }
        }
    }
    let settings = NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }));
    let depth = remaining.map_or(NativeValue::Null, NativeValue::Number);
    let result = native_value_call_with_this(
        custom,
        value.clone(),
        vec![depth, settings, NativeValue::Host("util", "inspect")],
        "[nodejs.util.inspect.custom]",
    );
    match result {
        NativeValue::String(text) => Some(NativeShape::Custom(text.to_utf8_lossy().to_string())),
        result if native_value_eq(&result, value) => None,
        result => Some(NativeShape::Replaced(result)),
    }
}

/// `<Buffer 61 62>`, with the properties a program gave it.
fn native_inspect_buffer(value: &NativeValue, options: &runtime::InspectOptions, user: &NativeValue) -> NativeShape {
    let bytes = native_value_bytes(value).expect("buffer storage");
    let mut text = runtime::inspect_buffer(&bytes).to_string();
    let keys = native_value_extra_keys(value);
    if !keys.is_empty() {
        let entries = keys.into_iter()
            .map(|key| (key.clone(), native_value_get(value.clone(), key)))
            .collect();
        let object = NativeValue::Object(runtime::Gc::new(NativeMap {
            null_prototype: true,
            symbol_properties: None,
            entries,
            hash_index: NativeHashIndex::default(),
        }));
        let mut settings = options.clone();
        settings.break_length = f64::INFINITY;
        settings.joined = true;
        let extras = native_inspect_with(&object, settings, user);
        text.pop();
        if runtime::bytes_len(&bytes) > 0.0 {
            text.push_str(", ");
        }
        text.push_str(extras.get(27..extras.len() - 2).unwrap_or_default());
        text.push('>');
    }
    NativeShape::Custom(text)
}

/// An own property whose value is data, enumerable or not.
fn native_inspect_own_value(value: &NativeValue, key: &'static str) -> Option<NativeValue> {
    let key = runtime::string(key);
    match native_getter_lookup(value, &key) {
        Some(runtime::OrdinaryProperty::Data(property)) => return Some(property.value),
        Some(runtime::OrdinaryProperty::Accessor(_)) => return None,
        None => {}
    }
    let (NativeValue::Object(object) | NativeValue::Record(_, object)) = value else { return None };
    object.with(|data| data.entries.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone()))
}

fn native_inspect_name(function: &NativeValue) -> String {
    match native_value_get(function.clone(), runtime::string("name")) {
        NativeValue::String(name) => name.to_utf8_lossy().to_string(),
        _ => String::new(),
    }
}

/// The constructor of builtin objects whose prototype is always the same.
fn native_inspect_brand(value: &NativeValue) -> Option<&'static str> {
    Some(match value {
        NativeValue::Map(_) => "Map",
        NativeValue::Promise(_) => "Promise",
        NativeValue::ArrayBuffer(_) => "ArrayBuffer",
        NativeValue::WeakRef(_) => "WeakRef",
        NativeValue::FinalizationRegistry(_) => "FinalizationRegistry",
        NativeValue::Regex(_) => "RegExp",
        NativeValue::Date(_) => "Date",
        NativeValue::Url(_) => "URL",
        NativeValue::AbortSignal(_) => "AbortSignal",
        NativeValue::ArrayIterator(_) | NativeValue::MapValuesIterator(_) => "Object",
        _ if native_value_is_array(value) => "Array",
        _ if native_value_is_typed_map(value) => "Map",
        _ if native_value_is_set(value) => "Set",
        _ if native_value_is_data_view(value) => "DataView",
        _ if native_value_is_buffer(value) => "Buffer",
        _ if native_value_is_sync_generator(value) || native_value_is_async_generator(value) => "Object",
        _ => return native_typed_array_tag(value),
    })
}

/// The name of the constructor a value was made by; `None` when its
/// prototype is null.
fn native_inspect_constructor(value: &NativeValue, remaining: Option<f64>) -> Option<String> {
    if let Some(name) = native_inspect_brand(value) {
        return Some(name.into());
    }
    if let Some(name) = native_inspect_instance_constructor(value) {
        return Some(name);
    }
    if matches!(value, NativeValue::RawJson(_)) {
        return None;
    }
    if !matches!(value, NativeValue::Object(_) | NativeValue::Record(..)) {
        return Some("Object".into());
    }
    let mut object = value.clone();
    let mut first = None;
    loop {
        if first.is_some() {
            let builtin = |prototype: NativeValue| native_value_eq(&object, &prototype);
            if builtin(native_object_prototype_value()) {
                return Some("Object".into());
            }
            if builtin(native_array_prototype_value()) {
                return Some("Array".into());
            }
            if builtin(native_error_prototype_value()) {
                return Some("Error".into());
            }
        }
        if let Some(constructor) = native_inspect_own_value(&object, "constructor")
            && native_value_is_function(&constructor)
        {
            let name = native_inspect_name(&constructor);
            let prototype = native_value_get(constructor, runtime::string("prototype"));
            if !name.is_empty() && native_inspect_inherits(value, &prototype) {
                return Some(name);
            }
        }
        object = match native_value_get_prototype(object) {
            NativeValue::Null => break,
            NativeValue::Undefined => return Some("Object".into()),
            prototype => prototype,
        };
        first.get_or_insert_with(|| object.clone());
        if let Some(name) = native_inspect_instance_constructor(&object) {
            return Some(name);
        }
    }
    let first = first?;
    if remaining.is_some_and(|remaining| remaining < 0.0) {
        return Some("Object <Complex prototype>".into());
    }
    let inner = native_inspect_constructor(&first, remaining.map(|remaining| remaining - 1.0));
    Some(format!("Object <{}>", inner.unwrap_or_else(|| {
        let mut settings = native_inspect_defaults();
        settings.custom = false;
        settings.depth = Some(-1.0);
        native_inspect_with(&first, settings, &NativeValue::Undefined)
    })))
}

/// Whether `prototype` is on the prototype chain of an ordinary object.
fn native_inspect_inherits(value: &NativeValue, prototype: &NativeValue) -> bool {
    let mut current = native_value_get_prototype(value.clone());
    while !matches!(current, NativeValue::Null | NativeValue::Undefined) {
        if native_value_eq(&current, prototype) {
            return true;
        }
        current = native_value_get_prototype(current);
    }
    false
}

/// The inherited `Symbol.toStringTag`; one the object shows among its own
/// properties is left out.
fn native_inspect_tag(value: &NativeValue, options: &runtime::InspectOptions) -> String {
    let key = runtime::symbol_well_known(runtime::WellKnownSymbol::ToStringTag);
    if let Some(own) = native_value_own_symbol_property(value, &key)
        && (own.enumerable || options.show_hidden)
    {
        return String::new();
    }
    if let Some(tag) = native_iterator_tag(value).or_else(|| native_builtin_tag(value)) {
        return tag.into();
    }
    if !native_inspect_reads_symbols(value) {
        return String::new();
    }
    match native_value_symbol_get(value.clone(), key) {
        NativeValue::String(tag) => tag.to_utf8_lossy().to_string(),
        _ => String::new(),
    }
}

fn native_inspect_prefix(constructor: Option<&str>, tag: &str, fallback: &str, size: Option<usize>) -> String {
    let size = size.map_or(String::new(), |size| format!("({size})"));
    let Some(constructor) = constructor else {
        return if tag.is_empty() || fallback == tag {
            format!("[{fallback}{size}: null prototype] ")
        } else {
            format!("[{fallback}{size}: null prototype] [{tag}] ")
        };
    };
    // The tag adds nothing when the constructor's name contains it as a word.
    let named = tag.is_empty() || constructor.find(tag).is_some_and(|start| {
        constructor[start + tag.len()..].chars().next()
            .is_none_or(|next| !next.to_lowercase().eq(std::iter::once(next)))
    });
    if named { format!("{constructor}{size} ") } else { format!("{constructor}{size} [{tag}] ") }
}

fn native_inspect_extra(name: &'static str) -> runtime::InspectKey {
    runtime::InspectKey { name: runtime::InspectName::Extra(name), hidden: false }
}

fn native_inspect_object(
    value: &NativeValue,
    options: &runtime::InspectOptions,
    remaining: Option<f64>,
) -> NativeShape {
    use runtime::InspectStyle as Style;
    if let Some(name) = native_inspect_foreign(value) {
        native_inspect_unported(&name);
    }
    let named = native_inspect_constructor(value, remaining);
    let constructor = named.as_deref();
    let tag = native_inspect_tag(value, options);
    let prefix = |fallback: &str, size| native_inspect_prefix(constructor, &tag, fallback, size);
    let shown = |length: usize| length.min(options.max_array_length as usize);
    let mut object = runtime::InspectObject::new(String::new(), Vec::new());
    let mut keys = native_inspect_keys(value, options);
    if native_value_is_array(value) {
        let length = native_array_map_length(value) as usize;
        if constructor != Some("Array") || !tag.is_empty() {
            object.prefix = prefix("Array", Some(length));
        }
        object.list = true;
        let slot = |index: usize| native_array_map_slot(value, index as f64);
        let mut index = 0;
        while index < length && object.items.len() < shown(length) {
            if let Some(element) = slot(index) {
                object.items.push(NativeItem::Value(element));
                index += 1;
                continue;
            }
            let start = index;
            while index < length && slot(index).is_none() {
                index += 1;
            }
            object.items.push(NativeItem::Holes(index - start));
        }
        if index < length {
            object.items.push(NativeItem::More(length - index));
        }
        object.numeric = keys.is_empty() && object.items.len() > 6 && (0..object.items.len()).all(|index| {
            matches!(slot(index), Some(NativeValue::Number(_) | NativeValue::BigInt(_)))
        });
    } else if let Some(set) = native_set_storage(value) {
        let entries = set.with(|data| data.entries.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>());
        let size = entries.len();
        object.prefix = prefix("Set", Some(size));
        object.items.extend(entries.into_iter().take(shown(size)).map(NativeItem::Value));
        if size > shown(size) {
            object.items.push(NativeItem::More(size - shown(size)));
        }
    } else if let Some(entries) = native_inspect_map_entries(value) {
        let size = entries.len();
        object.prefix = prefix("Map", Some(size));
        object.items.extend(entries.into_iter().take(shown(size)).map(|(key, value)| NativeItem::Pair(key, value)));
        if size > shown(size) {
            object.items.push(NativeItem::More(size - shown(size)));
        }
    } else if let Some(kind) = native_typed_array_tag(value) {
        let NativeValue::Number(length) = native_value_get_static(value.clone(), "length") else {
            unreachable!("typed array length")
        };
        let size = length as usize;
        object.prefix = prefix(kind, Some(size));
        object.list = true;
        for index in 0..shown(size) {
            object.items.push(NativeItem::Value(native_value_get(value.clone(), index.to_string().into())));
        }
        if size > shown(size) {
            object.items.push(NativeItem::More(size - shown(size)));
        }
        object.numeric = keys.is_empty() && !options.show_hidden;
        if options.show_hidden {
            for name in ["BYTES_PER_ELEMENT", "length", "byteLength", "byteOffset"] {
                object.items.push(NativeItem::Property(native_inspect_extra(name), native_value_get_static(value.clone(), name)));
            }
            let buffer = native_value_get_static(native_value_get_static(value.clone(), "buffer"), "byteLength");
            let label = native_inspect_label("[byteLength]", "string", options);
            let size = native_inspect_with(&buffer, options.clone(), &NativeValue::Undefined);
            object.items.push(NativeItem::Described(
                native_inspect_extra("buffer"),
                format!("ArrayBuffer {{ {label}: {size} }}"),
                Style::Plain,
            ));
        }
    } else if let NativeValue::MapValuesIterator(iterator) = value
        && !tag.starts_with("String")
    {
        let (entries, pairs) = native_inspect_iterator(iterator);
        object.prefix = format!("[{}] ", if pairs { tag.replace("Iterator", "Entries") } else { tag.clone() });
        let size = entries.len();
        object.items.extend(entries.into_iter().take(shown(size)).map(|(key, value)| match value {
            Some(value) => NativeItem::Entry(key, value),
            None => NativeItem::Value(key),
        }));
        if size > shown(size) {
            object.items.push(NativeItem::More(size - shown(size)));
        }
    } else if let Some((kind, payload)) = native_boxed_payload(value) {
        let text = match &payload {
            NativeValue::String(text) => runtime::inspect_string(text).to_string(),
            NativeValue::Number(number) => runtime::inspect_number(*number).to_string(),
            other => native_value_string(other.clone()).to_string(),
        };
        let class = match constructor {
            None => " (null prototype)".into(),
            Some(name) if name == kind => String::new(),
            Some(name) => format!(" ({name})"),
        };
        object.base = format!("[{kind}{class}: {text}]");
        if !tag.is_empty() && Some(tag.as_str()) != constructor {
            object.base.push_str(&format!(" [{tag}]"));
        }
        if keys.is_empty() {
            object.base_style = match &payload {
                NativeValue::String(_) => Style::String,
                NativeValue::Number(_) => Style::Number,
                _ => Style::Boolean,
            };
        }
    } else if native_value_is_function(value) {
        object.base = native_inspect_function(value, constructor, &tag);
        object.base_style = Style::Special;
    } else if constructor == Some("Object") {
        if !tag.is_empty() {
            object.prefix = prefix("Object", None);
        }
    } else if let NativeValue::Regex(regex) = value {
        object.base = runtime::inspect_regex(regex).to_string();
        object.base_style = Style::Regexp;
    } else if let NativeValue::Date(date) = value {
        object.base = runtime::date_value_inspect(date).to_string();
        object.base_style = Style::Date;
    } else if native_value_is_error(value) {
        object.base = native_inspect_error(value, constructor, &tag, options, &mut keys);
    } else if let NativeValue::ArrayBuffer(bytes) = value {
        object.prefix = prefix("ArrayBuffer", None);
        let length = runtime::bytes_len(bytes) as usize;
        let mut hex = (0..shown(length))
            .map(|index| format!("{:02x}", runtime::bytes_get(bytes, index as f64) as u8))
            .collect::<Vec<_>>()
            .join(" ");
        if length > shown(length) {
            let more = length - shown(length);
            hex.push_str(&format!(" ... {more} more byte{}", if more == 1 { "" } else { "s" }));
        }
        let label = native_inspect_label("[Uint8Contents]", "special", options);
        object.items.push(NativeItem::Text(format!("{label}: <{hex}>"), Style::Plain));
        object.items.push(NativeItem::Property(native_inspect_extra("byteLength"), NativeValue::Number(length as f64)));
    } else if native_value_is_data_view(value) {
        object.prefix = prefix("DataView", None);
        let storage = "\0js-rust.dataview.storage";
        keys.retain(|key| !matches!(key, NativeValue::String(key) if key == storage));
        let storage = native_value_get_static(value.clone(), storage);
        for (name, source) in [("byteLength", "length"), ("byteOffset", "byteOffset"), ("buffer", "buffer")] {
            object.items.push(NativeItem::Property(native_inspect_extra(name), native_value_get_static(storage.clone(), source)));
        }
    } else if let NativeValue::Promise(promise) = value {
        object.prefix = prefix("Promise", None);
        object.items.push(match runtime::promise_peek(promise) {
            None => NativeItem::Text("<pending>".into(), Style::Special),
            Some(Ok(value)) => NativeItem::Value(value),
            Some(Err(reason)) => NativeItem::Labeled("<rejected>", native_caught(reason)),
        });
    } else if let NativeValue::AbortSignal(signal) = value {
        object.prefix = prefix("AbortSignal", None);
        keys.push(NativeValue::String(runtime::string("aborted")));
        object.items.push(NativeItem::Property(
            runtime::InspectKey { name: runtime::InspectName::Text(runtime::string("aborted")), hidden: false },
            NativeValue::Boolean(runtime::abort_signal_aborted(signal)),
        ));
        keys.pop();
    } else {
        if matches!(native_builtin_tag(value), Some("WeakMap" | "WeakSet")) {
            if options.show_hidden {
                native_inspect_unported("the entries of a weak collection");
            }
            object.items.push(NativeItem::Text("<items unknown>".into(), Style::Special));
        }
        object.prefix = native_inspect_style(constructor, &tag);
    }
    let name = native_inspect_style(constructor, &tag);
    let name = name.trim_end();
    object.name = if constructor.is_some() { format!("[{name}]") } else { name.into() };
    object.properties = keys.len();
    for key in keys {
        object.items.push(native_inspect_property(value, key, options));
    }
    if options.show_hidden && remaining.is_none_or(|remaining| remaining >= 0.0) {
        native_inspect_inherited(value, options, &mut object);
    }
    NativeShape::Object(object)
}

fn native_inspect_label(text: &str, style: &str, options: &runtime::InspectOptions) -> String {
    if options.colors { runtime::inspect_styled(text, style) } else { text.into() }
}

fn native_inspect_style(constructor: Option<&str>, tag: &str) -> String {
    native_inspect_prefix(constructor, tag, "Object", None)
}

fn native_inspect_map_entries(value: &NativeValue) -> Option<Vec<(NativeValue, NativeValue)>> {
    if let Some(map) = native_map_subclass_backing(value) {
        return Some(map.with(|map| map.entries.clone()));
    }
    let entries = native_map_entries_immediate(value)?;
    Some(runtime::array_values(&entries).into_iter().filter_map(|entry| match entry {
        NativeValue::Array(entry) => Some((runtime::array_get(&entry, 0.0), runtime::array_get(&entry, 1.0))),
        _ => None,
    }).collect())
}

/// What a collection iterator still has to give, without advancing it.
fn native_inspect_iterator(
    iterator: &runtime::Gc<NativeMapValuesIterator>,
) -> (Vec<(NativeValue, Option<NativeValue>)>, bool) {
    iterator.with(|iterator| {
        let pairs = iterator.kind == SET_ENTRIES || iterator.kind == MAP_ENTRIES;
        let (Some(owner), Some(cursor)) = (&iterator.owner, &iterator.cursor) else {
            return (Vec::new(), pairs);
        };
        let start = cursor.index.get();
        let entries = if let Some(set) = native_set_storage(owner) {
            set.with(|data| data.entries.iter().skip(start)
                .map(|(key, _)| (key.clone(), pairs.then(|| key.clone())))
                .collect())
        } else {
            (start..).map_while(|index| native_map_entry_at(owner, index))
                .map(|(key, value)| match iterator.kind {
                    1 => (key, None),
                    MAP_ENTRIES => (key, Some(value)),
                    _ => (value, None),
                })
                .collect()
        };
        (entries, pairs)
    })
}

fn native_inspect_keys(value: &NativeValue, options: &runtime::InspectOptions) -> Vec<NativeValue> {
    let list = native_value_is_array(value) || native_typed_array_tag(value).is_some();
    if options.show_hidden && native_value_is_function(value) {
        native_inspect_unported("the hidden properties of a function");
    }
    let mut keys = if list {
        let mut keys = native_value_extra_keys(value);
        if options.show_hidden && native_value_is_array(value) {
            keys.insert(0, runtime::string("length"));
        }
        keys.into_iter().map(NativeValue::String).collect::<Vec<_>>()
    } else if native_value_plain_record_prototype(value).is_some()
        || native_value_is_instance(value)
        || native_value_is_function(value)
        || matches!(value, NativeValue::Regex(_) | NativeValue::Promise(_) | NativeValue::RawJson(_))
    {
        if options.show_hidden {
            return runtime::array_values(&native_reflect_own_keys(value.clone()));
        }
        let mut keys = match native_function_properties(value) {
            // A function keeps its own properties in an ordinary object.
            Some(store) if !matches!(value, NativeValue::Callable(_)) => {
                let NativeValue::Array(keys) = native_value_keys(NativeValue::Object(store)) else { unreachable!() };
                let mut keys = runtime::array_values(&keys);
                keys.retain(|key| !matches!(key, NativeValue::String(key) if key == "prototype"));
                keys
            }
            None if native_value_is_function(value) && native_inspect_class(value).is_none() => Vec::new(),
            _ => {
                let NativeValue::Array(keys) = native_value_keys(value.clone()) else { unreachable!() };
                runtime::array_values(&keys)
            }
        };
        if keys.is_empty() && native_inspect_error_constructor(value) {
            keys.push(NativeValue::String(runtime::string("stackTraceLimit")));
        }
        keys
    } else {
        Vec::new()
    };
    keys.extend(native_value_own_symbols(value).into_iter()
        .filter(|key| options.show_hidden
            || native_value_own_symbol_property(value, key).is_some_and(|property| property.enumerable))
        .map(NativeValue::Symbol));
    keys
}

fn native_inspect_property(value: &NativeValue, key: NativeValue, options: &runtime::InspectOptions) -> NativeItem {
    let data = |value: NativeValue, enumerable| runtime::OrdinaryProperty::Data(runtime::DataProperty {
        value, writable: true, enumerable, configurable: true,
    });
    let (name, property) = match key {
        NativeValue::Symbol(key) => {
            let accessor = match value {
                NativeValue::Object(object) | NativeValue::Record(_, object) => {
                    native_symbol_accessor(object, &runtime::PropertyKey::Symbol(key.clone()))
                }
                _ => None,
            };
            let property = accessor
                .or_else(|| native_value_own_symbol_property(value, &key).map(runtime::OrdinaryProperty::Data))
                .unwrap_or_else(|| data(NativeValue::Undefined, true));
            (runtime::InspectName::Symbol(runtime::symbol_to_string(&key)), property)
        }
        key => {
            let key = native_value_string(key);
            let property = native_getter_lookup(value, &key).unwrap_or_else(|| {
                let hidden = native_value_is_array(value) && key == "length" || native_error_hides(value, &key);
                data(native_value_get(value.clone(), key.clone()), !hidden)
            });
            (runtime::InspectName::Text(key), property)
        }
    };
    match property {
        runtime::OrdinaryProperty::Data(property) => {
            NativeItem::Property(runtime::InspectKey { name, hidden: !property.enumerable }, property.value)
        }
        runtime::OrdinaryProperty::Accessor(property) => {
            let key = runtime::InspectKey { name, hidden: !property.enumerable };
            let (get, set) = (
                !matches!(property.get, NativeValue::Undefined),
                !matches!(property.set, NativeValue::Undefined),
            );
            let label = match (get, set) {
                (true, true) => "Getter/Setter",
                (true, false) => "Getter",
                (false, true) => "Setter",
                (false, false) => {
                    return NativeItem::Property(key, NativeValue::Undefined);
                }
            };
            if get && (options.getters && !set || options.setters && set) {
                let read = native_value_call_with_this(property.get, value.clone(), Vec::new(), "getter");
                return NativeItem::Read(key, label, read);
            }
            NativeItem::Described(key, format!("[{label}]"), runtime::InspectStyle::Special)
        }
    }
}

/// With `showHidden`, the properties of up to three prototypes a program
/// defined that are not methods.
fn native_inspect_inherited(
    value: &NativeValue,
    options: &runtime::InspectOptions,
    object: &mut runtime::InspectObject<NativeValue>,
) {
    if !matches!(value, NativeValue::Object(_) | NativeValue::Record(..)) && !native_value_is_instance(value) {
        return;
    }
    let mut seen = runtime::array_values(&native_reflect_own_keys(value.clone()));
    let mut current = value.clone();
    for _ in 0..3 {
        current = native_value_get_prototype(current);
        if !matches!(current, NativeValue::Object(_) | NativeValue::Record(..)) {
            return;
        }
        if native_value_eq(&current, &native_object_prototype_value()) {
            return;
        }
        if let Some(constructor) = native_inspect_own_value(&current, "constructor")
            && native_value_is_function(&constructor)
            && native_node_global(&native_inspect_name(&constructor))
        {
            return;
        }
        let keys = runtime::array_values(&native_reflect_own_keys(current.clone()));
        for key in &keys {
            if matches!(key, NativeValue::String(key) if key == "constructor")
                || seen.iter().any(|seen| native_value_eq(seen, key))
            {
                continue;
            }
            let descriptor = native_own_property_descriptor(current.clone(), key.clone());
            if native_value_is_function(&native_value_get_static(descriptor, "value")) {
                continue;
            }
            object.items.push(native_inspect_property(&current, key.clone(), options));
            object.properties += 1;
        }
        seen.extend(keys);
    }
}

fn native_node_global(name: &str) -> bool {
    matches!(
        name,
        "Object" | "Function" | "Array" | "Number" | "Boolean" | "String" | "Symbol" | "Date" | "Promise"
            | "RegExp" | "Error" | "AggregateError" | "EvalError" | "RangeError" | "ReferenceError"
            | "SyntaxError" | "TypeError" | "URIError" | "ArrayBuffer" | "Uint8Array" | "Int8Array"
            | "Uint16Array" | "Int16Array" | "Uint32Array" | "Int32Array" | "Float32Array"
            | "Float64Array" | "Uint8ClampedArray" | "BigUint64Array" | "BigInt64Array" | "DataView"
            | "Map" | "BigInt" | "Set" | "Iterator" | "WeakMap" | "WeakSet" | "WeakRef" | "Proxy"
            | "Buffer" | "URL" | "URLSearchParams" | "TextEncoder" | "TextDecoder" | "AbortController"
            | "EventTarget" | "Event" | "FinalizationRegistry" | "SuppressedError"
    )
}

fn native_inspect_function(value: &NativeValue, constructor: Option<&str>, tag: &str) -> String {
    if let Some((name, parent)) = native_inspect_class(value) {
        let mut base = format!("class {}", if name.is_empty() { "(anonymous)" } else { &name });
        if !tag.is_empty() {
            base.push_str(&format!(" [{tag}]"));
        }
        if let Some(parent) = parent {
            base.push_str(&format!(" extends {parent}"));
        }
        return format!("[{base}]");
    }
    let source = native_function_to_string(value).map(|source| source.to_utf8_lossy().to_string());
    let kind = native_inspect_function_kind(source.as_deref().unwrap_or_default());
    let name = native_inspect_name(value);
    let mut base = if name.is_empty() { format!("[{kind} (anonymous)]") } else { format!("[{kind}: {name}]") };
    let _ = constructor;
    if !tag.is_empty() && tag != kind {
        base.push_str(&format!(" [{tag}]"));
    }
    base
}

/// `async` and generator functions tell themselves apart in their source.
fn native_inspect_function_kind(source: &str) -> &'static str {
    let source = source.trim_start();
    let (is_async, rest) = match source.strip_prefix("async") {
        // `async => 1` and `async() {}` only use the name.
        Some(rest) if rest.starts_with([' ', '\t', '\n', '\r', '*', '(', '[', '/']) => {
            let rest = rest.trim_start();
            let name = rest.starts_with("=>") || rest.starts_with('(') && native_inspect_method(rest);
            (!name, if name { source } else { rest })
        }
        _ => (false, source),
    };
    let generator = match rest.strip_prefix("function") {
        Some(rest) => rest.trim_start().starts_with('*'),
        None => rest.starts_with('*'),
    };
    match (is_async, generator) {
        (true, true) => "AsyncGeneratorFunction",
        (true, false) => "AsyncFunction",
        (false, true) => "GeneratorFunction",
        (false, false) => "Function",
    }
}

/// Whether a parameter list is followed by a body, as in a method, and not
/// by the arrow of an arrow function.
fn native_inspect_method(parameters: &str) -> bool {
    let mut depth = 0usize;
    for (index, character) in parameters.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return parameters[index + 1..].trim_start().starts_with('{');
                }
            }
            _ => {}
        }
    }
    false
}

/// The stack of an error, with the name of its class when the stack does not
/// tell. Properties the text already shows leave the list of keys.
fn native_inspect_error(
    value: &NativeValue,
    constructor: Option<&str>,
    tag: &str,
    options: &runtime::InspectOptions,
    keys: &mut Vec<NativeValue>,
) -> String {
    let text = |value: &NativeValue| match value {
        NativeValue::String(text) => Some(text.to_utf8_lossy().to_string()),
        _ => None,
    };
    let described = || native_value_string(native_error_prototype_to_string(value.clone())).to_utf8_lossy().to_string();
    let stack = native_value_get_static(value.clone(), "stack");
    let mut stack = match text(&stack) {
        Some(stack) if !stack.is_empty() => stack,
        None if native_value_test(&stack, "truthy") => {
            let stack = native_inspect(&stack, &NativeValue::Undefined);
            format!("{}\n    {}", described(), stack.replace('\n', "\n    "))
        }
        _ => described(),
    };
    let name = native_value_get_static(value.clone(), "name");
    let message = native_value_get_static(value.clone(), "message");
    let position = |keys: &[NativeValue], wanted: &str| {
        keys.iter().position(|key| matches!(key, NativeValue::String(key) if key == wanted))
    };
    if !options.show_hidden {
        if let Some(index) = position(keys, "stack") {
            keys.remove(index);
        }
        for (key, value) in [("message", &message), ("name", &name)] {
            if let Some(index) = position(keys, key)
                && text(value).is_none_or(|value| stack.contains(&value))
            {
                keys.remove(index);
            }
        }
    }
    let mut own = |key: &'static str| {
        if position(keys, key).is_none() && native_value_has_own(value.clone(), runtime::string(key)) {
            keys.push(NativeValue::String(runtime::string(key)));
        }
    };
    own("cause");
    if native_value_is_array(&native_value_get_static(value.clone(), "errors")) {
        own("errors");
    }
    let name = match &name {
        NativeValue::Undefined | NativeValue::Null => "Error".into(),
        name => text(name).unwrap_or_default(),
    };
    let regular = name.ends_with("Error")
        && stack.strip_prefix(&name).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '\n']));
    if constructor.is_none() || regular {
        let prefix = native_inspect_prefix(constructor, tag, "Error", None);
        let prefix = prefix.trim_end();
        let rest = stack.get(name.len()..).unwrap_or_default();
        if name != prefix {
            stack = if prefix.contains(&name) {
                format!("{prefix}{rest}")
            } else {
                format!("{prefix} [{name}]{rest}")
            };
        }
    }
    // A stack without frames prints in brackets.
    let message = text(&message).unwrap_or_default();
    let after = if message.is_empty() { 0 } else { stack.find(&message).map_or(0, |start| start + message.len()) };
    if !stack[after..].contains("\n    at") {
        stack = format!("[{stack}]");
    }
    stack
}

/// `console.log(...)` and `console.error(...)` of anything but plain text.
fn native_console(error: bool, args: Vec<NativeValue>) {
    console(error, &[native_format(&args, &NativeValue::Undefined)]);
}

fn native_console_dir(value: NativeValue, options: NativeValue) {
    let mut settings = native_inspect_defaults();
    settings.custom = false;
    console(false, &[native_inspect_with(&value, native_inspect_options(&options, settings), &options)]);
}

/// `util.format(...)`.
fn native_format(args: &[NativeValue], options: &NativeValue) -> String {
    let mut output = String::new();
    let mut used = 0;
    let mut join = "";
    if let Some(NativeValue::String(first)) = args.first() {
        let first = first.to_utf8_lossy();
        let first: &str = first.as_ref();
        if args.len() == 1 {
            return first.into();
        }
        let bytes = first.as_bytes();
        let mut last = 0;
        let mut index = 0;
        while index + 1 < bytes.len() {
            if bytes[index] != b'%' {
                index += 1;
                continue;
            }
            index += 1;
            let kind = bytes[index];
            if kind == b'%' {
                output.push_str(&first[last..index]);
                last = index + 1;
            } else if used + 1 != args.len() && b"sjdOoifc".contains(&kind) {
                used += 1;
                output.push_str(&first[last..index - 1]);
                output.push_str(&native_format_argument(kind, &args[used], options));
                last = index + 1;
            }
            index += 1;
        }
        if last != 0 {
            used += 1;
            join = " ";
            output.push_str(&first[last..]);
        }
    }
    for value in &args[used..] {
        output.push_str(join);
        match value {
            NativeValue::String(text) => output.push_str(&text.to_utf8_lossy()),
            value => output.push_str(&native_inspect(value, options)),
        }
        join = " ";
    }
    output
}

fn native_format_argument(kind: u8, value: &NativeValue, options: &NativeValue) -> String {
    let settings = || native_inspect_options(options, native_inspect_defaults());
    // Numbers and bigints print without color.
    let plain = |value: &NativeValue| {
        let mut settings = settings();
        settings.colors = false;
        native_inspect_with(value, settings, options)
    };
    let number = |value: f64| plain(&NativeValue::Number(value));
    match (kind, value) {
        (b'c', _) => String::new(),
        (b'O', _) => native_inspect(value, options),
        (b'o', _) => {
            let mut settings = settings();
            settings.show_hidden = true;
            settings.show_proxy = true;
            settings.depth = Some(4.0);
            native_inspect_with(value, settings, options)
        }
        (b'j', _) => {
            let args = vec![value.clone()];
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime::native_json_stringify(args)));
            match result {
                Ok(NativeValue::String(text)) => text.to_utf8_lossy().to_string(),
                Ok(_) => "undefined".into(),
                Err(payload) => {
                    let caught = runtime::caught_from_panic(payload);
                    let text = native_exception_string(&caught);
                    if text.to_utf8_lossy().starts_with("TypeError: Converting circular structure to JSON") {
                        return "[Circular]".into();
                    }
                    runtime::rethrow_caught(caught)
                }
            }
        }
        (_, NativeValue::Symbol(_)) if kind != b's' => "NaN".into(),
        (b's' | b'd' | b'i', NativeValue::BigInt(_)) => plain(value),
        (b'd', _) => number(if native_value_test(value, "objectInstance") {
            native_object_number(value.clone())
        } else {
            native_compare_number(value)
        }),
        (b'i', _) => number(runtime::number_parse_int(&native_value_string(value.clone()), 0.0)),
        (b'f', _) => number(runtime::number_parse_float(&native_value_string(value.clone()))),
        (_, NativeValue::Number(_)) => plain(value),
        (_, NativeValue::Symbol(symbol)) => runtime::symbol_to_string(symbol).to_utf8_lossy().to_string(),
        _ if !native_value_test(value, "object") || native_inspect_own_text(value) => {
            native_value_string(value.clone()).to_utf8_lossy().to_string()
        }
        _ => {
            let mut settings = settings();
            settings.depth = Some(0.0);
            settings.colors = false;
            settings.compact = 3.0;
            settings.joined = false;
            native_inspect_with(value, settings, options)
        }
    }
}

/// Whether the program gave the object its own conversion to text.
fn native_inspect_own_text(value: &NativeValue) -> bool {
    if !native_inspect_reads_symbols(value) {
        return false;
    }
    let method = native_value_get(value.clone(), runtime::string("toString"));
    if native_value_is_function(&method) {
        return !matches!(method, NativeValue::ObjectToString | NativeValue::ErrorPrototypeToString)
            && !native_value_is_error(value)
            || native_inspect_own_value(value, "toString").is_some();
    }
    let key = runtime::symbol_well_known(runtime::WellKnownSymbol::ToPrimitive);
    native_value_is_function(&native_value_symbol_get(value.clone(), key))
}

/// `util.format`, `util.formatWithOptions` and `util.inspect` as functions.
fn native_util_text(name: &str, args: &[NativeValue]) -> NativeValue {
    let text = match name {
        "inspect" => native_util_inspect(args),
        "format" => match args {
            [text @ NativeValue::String(_)] => return text.clone(),
            args => native_format(args, &NativeValue::Undefined),
        },
        _ => {
            let options = args.first().cloned().unwrap_or(NativeValue::Undefined);
            if !native_value_test(&options, "object") {
                runtime::throw_type_error_code(
                    format!(
                        "The \"inspectOptions\" argument must be of type object. Received {}",
                        native_util_inherits_received(&options)
                    ),
                    "ERR_INVALID_ARG_TYPE",
                );
            }
            match &args[1..] {
                [text @ NativeValue::String(_)] => return text.clone(),
                args => native_format(args, &options),
            }
        }
    };
    NativeValue::String(runtime::string(&text))
}

/// `options.stylize(text, style)` of a custom inspection function.
fn native_inspect_stylize(colors: bool, text: NativeValue, style: NativeValue) -> NativeValue {
    let (NativeValue::String(style), true) = (style, colors) else { return text };
    let text = native_value_string(text).to_utf8_lossy().to_string();
    NativeValue::String(runtime::string(&runtime::inspect_styled(&text, &style.to_utf8_lossy())))
}

fn native_util_inspect_call(args: &runtime::JsArray<NativeValue>) -> runtime::JsString {
    native_value_string(native_util_text("inspect", &runtime::array_values(args)))
}

fn native_util_format_call(args: &runtime::JsArray<NativeValue>) -> runtime::JsString {
    native_value_string(native_util_text("format", &runtime::array_values(args)))
}

fn native_util_format_with_options_call(args: &runtime::JsArray<NativeValue>) -> runtime::JsString {
    native_value_string(native_util_text("formatWithOptions", &runtime::array_values(args)))
}

/// A builtin object that is no class instance and whose Node representation
/// is not known here.
fn native_inspect_foreign_value(value: &NativeValue) -> Option<String> {
    let known = matches!(
        value,
        NativeValue::Object(_) | NativeValue::Record(..) | NativeValue::RawJson(_)
    ) || native_value_is_function(value)
        || native_value_plain_record_prototype(value).is_some()
        || native_inspect_brand(value).is_some();
    (!known).then(|| match native_builtin_tag(value) {
        Some(tag) => format!("a {tag}"),
        None => "this kind of builtin object".into(),
    })
}
