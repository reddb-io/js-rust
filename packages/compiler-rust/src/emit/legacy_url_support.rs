// Node's legacy one-argument url.parse differs from WHATWG URL: retain
// explicit default ports, raw query text and path segments, including "..".
fn native_legacy_url_parse(input: NativeValue) -> NativeValue {
    thread_local! { static WARNED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if !WARNED.with(|flag| flag.replace(true)) {
        runtime::process_next_tick(Box::new(|| {
            runtime::process_warning_report(
                &runtime::string("DeprecationWarning"),
                &runtime::string(
                    "`url.parse()` behavior is not standardized and prone to errors that have security implications. Use the WHATWG URL API instead. CVEs are not issued for `url.parse()` vulnerabilities.",
                ),
                Some(&runtime::string("DEP0169")),
                None,
            );
        }));
    }
    let NativeValue::String(input) = input else {
        runtime::throw_type_error("The url argument must be a string".into())
    };
    let unsupported = || -> ! {
        runtime::throw_error_code("js-rust: unsupported legacy URL syntax".into(), "JSR1031")
    };
    let Some(text) = input.well_formed_utf8() else {
        unsupported()
    };
    let text = text.trim();
    if !text.is_ascii()
        || text
            .bytes()
            .any(|b| b <= 32 || b >= 127 || b"\\<>`{}|\"'^".contains(&b))
    {
        unsupported();
    }
    let (path_query, hash) = text.split_at(text.find('#').unwrap_or(text.len()));
    let (base, search) = path_query.split_at(path_query.find('?').unwrap_or(path_query.len()));
    let mut scheme = String::new();
    let mut hostname = String::new();
    let mut port = "";
    let mut path = base;
    if let Some((prefix, rest)) = base
        .split_once("://")
        .filter(|(prefix, _)| !prefix.contains('/'))
    {
        scheme = format!("{}:", prefix.to_ascii_lowercase());
        if !matches!(scheme.as_str(), "http:" | "https:") {
            unsupported();
        }
        let (authority, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        if authority.is_empty() || authority.contains('@') || authority.contains('[') {
            unsupported();
        }
        let host = if let Some((name, digits)) = authority.rsplit_once(':') {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                unsupported();
            }
            port = digits;
            name
        } else {
            authority
        };
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            unsupported();
        }
        hostname = host.to_ascii_lowercase();
        path = if tail.is_empty() { "/" } else { tail };
    } else if base.split('/').next().unwrap_or("").contains(':') || base.starts_with("//") {
        unsupported();
    }
    let host = if port.is_empty() {
        hostname.clone()
    } else {
        format!("{hostname}:{port}")
    };
    let request = format!("{path}{search}");
    let origin = if scheme.is_empty() {
        String::new()
    } else {
        format!("{scheme}//{host}")
    };
    let string = |s: &str| NativeValue::String(runtime::string(s));
    let nullable = |s: &str| {
        if s.is_empty() {
            NativeValue::Null
        } else {
            string(s)
        }
    };
    let entries = [
        ("protocol", nullable(&scheme)),
        (
            "slashes",
            if scheme.is_empty() {
                NativeValue::Null
            } else {
                NativeValue::Boolean(true)
            },
        ),
        ("auth", NativeValue::Null),
        ("host", nullable(&host)),
        ("port", nullable(port)),
        ("hostname", nullable(&hostname)),
        ("hash", nullable(hash)),
        ("search", nullable(search)),
        (
            "query",
            search
                .strip_prefix('?')
                .map(string)
                .unwrap_or(NativeValue::Null),
        ),
        ("pathname", nullable(path)),
        ("path", nullable(&request)),
        ("href", string(&format!("{origin}{request}{hash}"))),
    ]
    .into_iter()
    .map(|(name, value)| (runtime::string(name), value))
    .collect();
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries,
        hash_index: NativeHashIndex::default(),
    }))
}

fn native_legacy_url_component(input: &NativeValue, key: &str) -> String {
    match native_value_get(input.clone(), runtime::string(key)) {
        NativeValue::Null | NativeValue::Undefined => String::new(),
        NativeValue::String(value) => value.to_utf8_lossy().to_string(),
        NativeValue::Number(n) if key == "port" => {
            runtime::number_to_string(n).to_utf8_lossy().to_string()
        }
        _ => runtime::throw_error_code(
            format!("js-rust: unsupported url.format field {key}"),
            "JSR1031",
        ),
    }
}

fn native_legacy_url_format(input: NativeValue) -> runtime::JsString {
    if let NativeValue::Url(value) = &input {
        return runtime::url_href(value);
    }
    if !matches!(&input, NativeValue::Object(_) | NativeValue::Record(..)) {
        runtime::throw_type_error("url.format requires a URL object".into());
    }
    let field = |key| native_legacy_url_component(&input, key);
    let mut scheme = field("protocol");
    if !scheme.is_empty() && !scheme.ends_with(':') {
        scheme.push(':');
    }
    if !matches!(scheme.as_str(), "http:" | "https:") || !field("auth").is_empty() {
        runtime::throw_error_code(
            "js-rust: unsupported url.format protocol or credentials".into(),
            "JSR1031",
        );
    }
    let mut host = field("host");
    if host.is_empty() {
        host = field("hostname");
        if host.contains(':') && !host.starts_with('[') {
            host = format!("[{host}]");
        }
        let port = field("port");
        if !port.is_empty() {
            host.push(':');
            host.push_str(&port);
        }
    }
    if host.is_empty() {
        runtime::throw_error_code("js-rust: missing url.format host".into(), "JSR1031");
    }
    let mut path = field("pathname").replace('?', "%3F").replace('#', "%23");
    if !path.is_empty() && !path.starts_with('/') {
        path.insert(0, '/');
    }
    let mut search = field("search").replace('#', "%23");
    if search.is_empty() && !field("query").is_empty() {
        runtime::throw_error_code(
            "js-rust: url.format query objects require a search string".into(),
            "JSR1031",
        );
    }
    if !search.is_empty() && !search.starts_with('?') {
        search.insert(0, '?');
    }
    let mut hash = field("hash");
    if !hash.is_empty() && !hash.starts_with('#') {
        hash.insert(0, '#');
    }
    runtime::string(&format!("{scheme}//{host}{path}{search}{hash}"))
}

fn native_legacy_url_resolve(base: NativeValue, relative: NativeValue) -> runtime::JsString {
    let (NativeValue::String(base), NativeValue::String(relative)) = (base, relative) else {
        runtime::throw_type_error("url.resolve requires strings".into());
    };
    let Some(origin) = runtime::url_parse(&base) else {
        runtime::throw_error_code(
            "js-rust: url.resolve requires an absolute base".into(),
            "JSR1031",
        )
    };
    let scheme = runtime::url_protocol(&origin);
    if !(scheme == "http:" || scheme == "https:") {
        runtime::throw_error_code("js-rust: url.resolve requires http(s)".into(), "JSR1031")
    }
    runtime::url_href(&runtime::url_new_base(&relative, &base))
}
