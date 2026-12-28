// `http.Agent` and `https.Agent`: the options, limits and counters a program
// reads from an agent. Native requests open their own connections, so the
// pool stays empty and the methods that move sockets through it refuse.

fn native_http_agent_table() -> NativeValue {
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: true,
        symbol_properties: None,
        entries: Vec::new(),
        hash_index: NativeHashIndex::default(),
    }))
}

/// The constructor. It assigns through setters, as Node does, because a
/// subclass can replace `defaultPort` and `protocol` with accessors.
fn native_http_agent_init(agent: NativeValue, options: NativeValue, secure: bool) {
    let settings = native_http_agent_table();
    if native_value_test(&options, "objectInstance") {
        for key in native_value_own_keys(&options) {
            let value = native_value_get(options.clone(), key.clone());
            native_value_set(settings.clone(), key, value);
        }
    }
    let read = |name: &str| native_value_get(settings.clone(), runtime::string(name));
    let text = |value: &str| NativeValue::String(runtime::string(value));
    let configure = |name: &str, value: NativeValue| {
        native_value_set(settings.clone(), runtime::string(name), value);
    };
    let assign = |name: &str, value: NativeValue| {
        native_value_set(agent.clone(), runtime::string(name), value);
    };
    let or_undefined = |limit: NativeValue| match limit {
        NativeValue::Undefined => NativeValue::Number(f64::INFINITY),
        limit => limit,
    };
    let or = |name: &str, default: NativeValue| {
        let value = read(name);
        if native_value_test(&value, "truthy") { value } else { default }
    };
    if secure {
        for (name, default) in [("defaultPort", NativeValue::Number(443.0)), ("protocol", text("https:"))] {
            if native_value_test(&read(name), "nullish") {
                configure(name, default);
            }
        }
    }
    assign("options", settings.clone());
    assign("defaultPort", or("defaultPort", NativeValue::Number(80.0)));
    assign("protocol", or("protocol", text("http:")));
    if matches!(read("noDelay"), NativeValue::Undefined) {
        configure("noDelay", NativeValue::Boolean(true));
    }
    configure("path", NativeValue::Null);
    for name in ["requests", "sockets", "freeSockets"] {
        assign(name, native_http_agent_table());
    }
    assign("keepAliveMsecs", or("keepAliveMsecs", NativeValue::Number(1000.0)));
    assign("keepAlive", or("keepAlive", NativeValue::Boolean(false)));
    assign("maxSockets", or("maxSockets", NativeValue::Number(f64::INFINITY)));
    assign("maxFreeSockets", or("maxFreeSockets", NativeValue::Number(256.0)));
    let scheduling = or("scheduling", text("lifo"));
    assign("scheduling", scheduling.clone());
    let limit = or_undefined(read("maxTotalSockets"));
    assign("maxTotalSockets", limit.clone());
    assign("totalSocketCount", NativeValue::Number(0.0));
    let buffer = match read("agentKeepAliveTimeoutBuffer") {
        NativeValue::Number(buffer) if buffer >= 0.0 && buffer.is_finite() => buffer,
        _ => 1000.0,
    };
    assign("agentKeepAliveTimeoutBuffer", NativeValue::Number(buffer));
    if native_value_test(&read("proxyEnv"), "objectInstance") {
        native_http_not_ported("the proxyEnv option of http.Agent".into());
    }
    if !matches!(&scheduling, NativeValue::String(name) if *name == "lifo" || *name == "fifo") {
        let received = match &scheduling {
            NativeValue::String(name) => format!("'{name}'"),
            other => native_value_inspect(other.clone()),
        };
        runtime::throw_type_error_code(
            format!("The argument 'scheduling' must be one of: 'fifo', 'lifo'. Received {received}"),
            "ERR_INVALID_ARG_VALUE",
        );
    }
    match limit {
        NativeValue::Number(limit) if limit >= 1.0 => {}
        NativeValue::Number(limit) => runtime::throw_range_error_code(
            format!(
                "The value of \"maxTotalSockets\" is out of range. It must be >= 1. Received {}",
                js_string_number(limit)
            ),
            "ERR_OUT_OF_RANGE",
        ),
        other => runtime::throw_type_error_code(
            format!(
                "The \"maxTotalSockets\" argument must be of type number. Received {}",
                native_util_inherits_received(&other)
            ),
            "ERR_INVALID_ARG_TYPE",
        ),
    }
    if secure {
        assign(
            "maxCachedSessions",
            match read("maxCachedSessions") {
                NativeValue::Undefined => NativeValue::Number(100.0),
                sessions => sessions,
            },
        );
        assign(
            "_sessionCache",
            native_http_object(vec![
                (runtime::string("map"), native_http_object(Vec::new())),
                (runtime::string("list"), NativeValue::Array(runtime::array_new(Vec::new()))),
            ]),
        );
    }
}

/// What a request takes from its agent.
struct NativeHttpRequestAgent {
    value: NativeValue,
    protocol: String,
    port: Option<f64>,
    keep_alive: bool,
    max_sockets: f64,
    timeout: Option<f64>,
    reject_unauthorized: Option<bool>,
    ca: Option<runtime::JsString>,
}

// The requests of agents with a finite `maxSockets`, while any is active.
thread_local! { static NATIVE_HTTP_POOLS: std::cell::RefCell<Vec<(NativeValue, runtime::JsHttpAgent, usize)>> = const { std::cell::RefCell::new(Vec::new()) }; }

fn clear_native_http_pools() {
    NATIVE_HTTP_POOLS.with(|pools| pools.borrow_mut().clear());
}

fn native_http_pool_release(agent: &NativeValue) {
    NATIVE_HTTP_POOLS.with(|pools| {
        let mut pools = pools.borrow_mut();
        if let Some(index) = pools.iter().position(|(owner, ..)| native_value_eq(owner, agent)) {
            pools[index].2 -= 1;
            if pools[index].2 == 0 {
                pools.remove(index);
            }
        }
    });
}

impl NativeHttpRequestAgent {
    fn pool(&self, secure: bool) -> Option<runtime::JsHttpAgent> {
        if !self.max_sockets.is_finite() {
            return None;
        }
        NATIVE_HTTP_POOLS.with(|pools| {
            let mut pools = pools.borrow_mut();
            if let Some((_, pool, active)) = pools.iter_mut().find(|(owner, ..)| native_value_eq(owner, &self.value)) {
                if secure && *active as f64 >= self.max_sockets {
                    native_http_not_ported("queueing https requests beyond an agent's maxSockets".into());
                }
                *active += 1;
                runtime::http_agent_number_set(pool, "maxSockets", self.max_sockets);
                return Some(pool.clone());
            }
            let pool = runtime::http_agent_new(secure, false, -1.0, self.max_sockets, -1.0, 0.0, -1.0);
            pools.push((self.value.clone(), pool.clone(), 1));
            Some(pool)
        })
    }
}

fn native_http_request_agent(secure: bool, input: &NativeValue) -> NativeHttpRequestAgent {
    let module = if secure { "https" } else { "http" };
    let mut request = NativeHttpRequestAgent {
        value: NativeValue::Undefined,
        protocol: format!("{module}:"),
        port: None,
        keep_alive: true,
        max_sockets: f64::INFINITY,
        timeout: None,
        reject_unauthorized: None,
        ca: None,
    };
    let given = match input {
        NativeValue::Object(_) | NativeValue::Record(..) => native_value_get(input.clone(), runtime::string("agent")),
        _ => NativeValue::Undefined,
    };
    let agent = match given {
        NativeValue::Boolean(false) => {
            request.keep_alive = false;
            return request;
        }
        NativeValue::Undefined | NativeValue::Null => {
            // Only a program that reads the module as an object can have
            // replaced the shared agent.
            let namespace = NATIVE_MODULE_NAMESPACES.with(|slots| {
                slots.borrow().iter().find(|(name, _)| *name == module).map(|(_, value)| value.clone())
            });
            if let Some(namespace) = namespace
                && native_http_agent_kind(&native_value_get(namespace, runtime::string("globalAgent"))) != Some(true)
            {
                native_http_not_ported(format!("a request through a replaced {module}.globalAgent"));
            }
            return request;
        }
        agent => agent,
    };
    match native_http_agent_kind(&agent) {
        Some(true) => {}
        Some(false) => native_http_not_ported("a request through an Agent subclass with its own socket methods".into()),
        None if native_value_test(&agent, "objectInstance")
            && native_value_is_function(&native_value_get(agent.clone(), runtime::string("addRequest"))) =>
        {
            native_http_not_ported("a request through an agent that does not extend http.Agent".into())
        }
        None => runtime::throw_type_error_code(
            format!(
                "The \"options.agent\" property must be one of Agent-like Object, undefined, or false. Received {}",
                native_util_inherits_received(&agent)
            ),
            "ERR_INVALID_ARG_TYPE",
        ),
    }
    let read = |name: &str| native_value_get(agent.clone(), runtime::string(name));
    if let NativeValue::String(protocol) = read("protocol")
        && !protocol.is_empty()
    {
        request.protocol = protocol.to_utf8_lossy().to_string();
    }
    if let NativeValue::Number(port) = read("defaultPort")
        && port != 0.0
    {
        request.port = Some(port);
    }
    if let NativeValue::Number(limit) = read("maxSockets") {
        request.max_sockets = limit;
    }
    request.keep_alive = native_value_test(&read("keepAlive"), "truthy") || request.max_sockets.is_finite();
    let options = read("options");
    if native_value_test(&options, "objectInstance") {
        for key in native_value_own_keys(&options) {
            let value = native_value_get(options.clone(), key.clone());
            match (key.well_formed_utf8().unwrap_or_default(), value) {
                (_, NativeValue::Undefined)
                | (
                    "keepAlive" | "keepAliveMsecs" | "maxSockets" | "maxFreeSockets" | "maxTotalSockets"
                    | "scheduling" | "noDelay" | "path" | "defaultPort" | "protocol"
                    | "agentKeepAliveTimeoutBuffer" | "maxCachedSessions",
                    _,
                ) => {}
                ("timeout", NativeValue::Number(timeout)) => {
                    request.timeout = (timeout > 0.0).then_some(timeout);
                }
                ("rejectUnauthorized", value) => {
                    request.reject_unauthorized = Some(!matches!(value, NativeValue::Boolean(false)));
                }
                ("ca", NativeValue::String(ca)) => request.ca = Some(ca),
                (name, _) => native_http_not_ported(format!("a request with the http.Agent option '{name}'")),
            }
        }
    }
    request.value = agent;
    request
}

/// The key of the pool a request's socket belongs to.
fn native_http_agent_name(options: NativeValue, secure: bool) -> NativeValue {
    let read = |name: &str| match &options {
        NativeValue::Undefined => NativeValue::Undefined,
        options => native_value_get(options.clone(), runtime::string(name)),
    };
    let shown = |name: &str| {
        let value = read(name);
        if native_value_test(&value, "truthy") {
            native_value_string(value).to_utf8_lossy().to_string()
        } else {
            String::new()
        }
    };
    let host = match shown("host") {
        host if host.is_empty() => "localhost".to_string(),
        host => host,
    };
    let mut name = format!("{host}:{}:{}", shown("port"), shown("localAddress"));
    if let NativeValue::Number(family) = read("family")
        && (family == 4.0 || family == 6.0)
    {
        name.push_str(&format!(":{family}"));
    }
    let path = shown("socketPath");
    if !path.is_empty() {
        name.push_str(&format!(":{path}"));
    }
    if !secure {
        return NativeValue::String(runtime::string(&name));
    }
    for key in [
        "ca", "cert", "clientCertEngine", "ciphers", "key", "pfx", "rejectUnauthorized", "servername",
        "minVersion", "maxVersion", "secureProtocol", "crl", "honorCipherOrder", "ecdhCurve", "dhparam",
        "secureOptions", "sessionIdContext", "sigalgs", "privateKeyIdentifier", "privateKeyEngine",
    ] {
        name.push(':');
        match key {
            "rejectUnauthorized" | "honorCipherOrder" | "secureOptions" => {
                let value = read(key);
                if !matches!(value, NativeValue::Undefined) {
                    name.push_str(&native_value_string(value).to_utf8_lossy());
                }
            }
            "servername" if native_value_eq(&read("servername"), &read("host")) => {}
            "sigalgs" if native_value_test(&read(key), "truthy") => {
                native_http_not_ported("the name of an https.Agent pool with sigalgs".into());
            }
            _ => name.push_str(&shown(key)),
        }
    }
    NativeValue::String(runtime::string(&name))
}

fn native_http_agent_method(owner: &str, name: &str, agent: NativeValue, options: NativeValue) -> NativeValue {
    match name {
        "getName" => native_http_agent_name(options, owner == "https.Agent"),
        "destroy" => {
            for pool in ["freeSockets", "sockets"] {
                let pool = native_value_get(agent.clone(), runtime::string(pool));
                for key in native_value_own_keys(&pool) {
                    let sockets = native_value_get(pool.clone(), key);
                    for socket in native_value_apply_arguments(&sockets) {
                        let destroy = native_value_get(socket.clone(), runtime::string("destroy"));
                        native_value_call_with_this(destroy, socket, Vec::new(), "destroy");
                    }
                }
            }
            NativeValue::Undefined
        }
        _ => native_http_not_ported(format!("{owner}.prototype.{name}")),
    }
}
