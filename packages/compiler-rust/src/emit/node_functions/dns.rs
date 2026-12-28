fn native_node_dns_call(_: &str, _: NativeValue, mut args: Vec<NativeValue>) -> NativeValue {
    let callback = args.pop().unwrap_or(NativeValue::Undefined);
    if !native_value_is_function(&callback) {
        native_fs_invalid("callback", "of type function", &callback);
    }
    let options = args.get(1).cloned().unwrap_or(NativeValue::Undefined);
    let option = |name: &str| native_fs_option(Some(&options), name);
    let family = if matches!(options, NativeValue::Number(_)) { options.clone() } else { option("family") };
    let family = match &family {
        NativeValue::Undefined | NativeValue::Null => 0.0,
        NativeValue::Number(family) if matches!(*family, 0.0 | 4.0 | 6.0) => *family,
        NativeValue::String(family) if family == "IPv4" => 4.0,
        NativeValue::String(family) if family == "IPv6" => 6.0,
        family => runtime::throw_type_error_code(
            format!(
                "The property 'options.family' must be one of: 0, 4, 6. Received {}",
                native_value_inspect(family.clone())
            ),
            "ERR_INVALID_ARG_VALUE",
        ),
    };
    if !matches!(option("hints"), NativeValue::Undefined | NativeValue::Number(0.0)) {
        native_host_unported("dns", "lookup with hints");
    }
    let ipv4_first = matches!(option("order"), NativeValue::String(order) if order == "ipv4first")
        || matches!(option("verbatim"), NativeValue::Boolean(false));
    let all = native_value_test(&option("all"), "truthy");
    let row = |address: runtime::JsString, family: f64| {
        native_literal_object(vec![
            (runtime::string("address"), NativeValue::String(address)),
            (runtime::string("family"), NativeValue::Number(family)),
        ])
    };
    let deliver = move |rows: Vec<(runtime::JsString, f64)>| {
        let mut args = vec![NativeValue::Null];
        if all {
            args.push(NativeValue::Array(runtime::array_new(
                rows.into_iter().map(|(address, family)| row(address, family)).collect(),
            )));
        } else if let Some((address, family)) = rows.into_iter().next() {
            args.extend([NativeValue::String(address), NativeValue::Number(family)]);
        }
        args
    };
    let hostname = match args.first() {
        Some(NativeValue::String(hostname)) if !hostname.is_empty() => hostname.clone(),
        Some(NativeValue::String(_) | NativeValue::Undefined | NativeValue::Null) | None => {
            // Node answers a missing name without asking the resolver.
            let results = if all {
                deliver(Vec::new())
            } else {
                let family = NativeValue::Number(if family == 6.0 { 6.0 } else { 4.0 });
                vec![NativeValue::Null, NativeValue::Null, family]
            };
            runtime::process_next_tick(Box::new(move || {
                native_value_call(callback, results, "dns.lookup callback");
            }));
            return native_literal_object(Vec::new());
        }
        Some(hostname) => native_fs_invalid("hostname", "of type string", hostname),
    };
    runtime::dns_lookup_all(
        &hostname,
        family,
        ipv4_first,
        std::rc::Rc::new(move |result| {
            let args = match result {
                Ok(rows) => deliver(rows),
                Err(error) => vec![native_caught(runtime::caught_value(error))],
            };
            native_value_call(callback.clone(), args, "dns.lookup callback");
        }),
    );
    native_literal_object(Vec::new())
}
