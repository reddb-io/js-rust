use super::*;

pub(super) fn expression(
    value: &Expr,
    function: &Function,
    module: &Emission<'_>,
) -> Option<String> {
    let Expr::LibCall { r#fn, args, .. } = value else {
        return None;
    };
    if r#fn == "bun.connect" {
        return Some(format!(
            "native_bun_connect({}, {}, {}, {}, {}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            expr(&args[2], function, module),
            expr(&args[3], function, module),
            expr(&args[4], function, module),
            expr(&args[5], function, module),
            expr(&args[6], function, module),
        ));
    }
    if r#fn == "dgram.createSocketType" {
        return Some(format!(
            "native_dgram_socket_value(native_dgram_create(&({}), false))",
            expr(&args[0], function, module)
        ));
    }
    if r#fn == "dgram.createSocketOptions" {
        return Some(format!(
            "native_dgram_socket_value(native_dgram_create_options({}))",
            expr(&args[0], function, module)
        ));
    }
    if r#fn == "http.agentInit" || r#fn == "https.agentInit" {
        return Some(format!(
            "native_http_agent_init({}, {}, {})",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
            r#fn == "https.agentInit"
        ));
    }
    if (r#fn == "http.agentMethod" || r#fn == "https.agentMethod")
        && let Expr::StrLit { value: name, .. } = &args[0]
    {
        return Some(format!(
            "native_http_agent_method({:?}, {name:?}, {}, {})",
            if r#fn == "https.agentMethod" {
                "https.Agent"
            } else {
                "http.Agent"
            },
            expr(&args[1], function, module),
            expr(&args[2], function, module)
        ));
    }
    if r#fn == "http.request" || r#fn == "https.request" {
        return Some(format!(
            "native_http_client_request({}, {}, {})",
            r#fn == "https.request",
            expr(&args[0], function, module),
            expr(&args[1], function, module)
        ));
    }
    if r#fn == "net.createServer" {
        return Some("native_net_server_value(runtime::net_server_new())".into());
    }
    if r#fn == "https.createServer" || r#fn == "https.createServerListener" {
        let options = expr(&args[0], function, module);
        let callback = args.get(1).map_or_else(
            || "NativeValue::Undefined".to_string(),
            |arg| values::boxed(&arg.ty(), &expr(arg, function, module), module),
        );
        return Some(format!("native_https_server({options}, {callback})"));
    }
    if r#fn == "http.createServer" {
        return Some("native_http_server_value(runtime::http_server_new())".into());
    }
    if r#fn == "http.createServerListener" {
        let callback = values::boxed(&args[0].ty(), &expr(&args[0], function, module), module);
        return Some(format!(
            "{{ let callback = {callback}; let server = runtime::http_server_new(); native_net_server_listener(&server, &runtime::string(\"request\"), callback, false); native_http_server_value(server) }}"
        ));
    }
    if r#fn == "net.socketNew" {
        return Some("native_net_socket_value(runtime::net_socket_new())".into());
    }
    if r#fn == "net.blockListNew" {
        return Some("NativeValue::BlockList(Default::default())".into());
    }
    if r#fn == "net.createServerListener" {
        let callback = values::boxed(&args[0].ty(), &expr(&args[0], function, module), module);
        return Some(format!(
            "{{ let callback = {callback}; let server = runtime::net_server_new(); native_net_server_listener(&server, &runtime::string(\"connection\"), callback, false); native_net_server_value(server) }}"
        ));
    }
    if r#fn == "net.connectOptions" {
        return Some(format!(
            "{{ let options = {}; for key in native_value_own_keys(&options) {{ let known = matches!(key.well_formed_utf8(), Some(\"host\" | \"port\" | \"timeout\")); if !known && !matches!(native_value_get(options.clone(), key.clone()), NativeValue::Undefined) {{ runtime::throw_error_code(format!(\"js-rust: net.connect option '{{}}' is not ported\", key), \"JSR1031\") }} }} let host = native_value_string(native_value_get(options.clone(), runtime::string(\"host\"))); let port = native_compare_number(&native_value_get(options.clone(), runtime::string(\"port\"))); let socket = runtime::net_socket_connect(port, &host); if let NativeValue::Number(delay) = native_value_get(options, runtime::string(\"timeout\")) {{ runtime::net_socket_set_timeout(&socket, delay); }} native_net_socket_value(socket) }}",
            expr(&args[0], function, module),
        ));
    }
    if r#fn == "tls.connectOptions" {
        return Some(format!(
            "{{ let options = {}; let callback = {}; native_tls_connect_options(options, callback) }}",
            expr(&args[0], function, module),
            expr(&args[1], function, module),
        ));
    }
    (r#fn == "net.createConnectionPath").then(|| {
        format!(
            "{{ let socket = runtime::net_socket_connect_path(&({})); native_net_socket_value(socket) }}",
            expr(&args[0], function, module)
        )
    })
}
