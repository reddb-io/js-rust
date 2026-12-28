use super::*;

pub(super) fn apis() -> Vec<Api> {
    let mut incoming = Api::native(
        "http",
        "IncomingMessage",
        Lowering::Property,
        vec![Builtin {
            ir: "http.incomingMessageConstructor",
            args: vec![],
            result: Type::Dyn,
            implementation: Implementation::Emitter("values"),
        }],
        "Stable native constructor identity for IncomingMessage prototype checks; construction is not exposed",
        &["packages/compiler-rust/tests/native.rs"],
    );
    incoming.access = Access::Property;
    let mut response = Api::native(
        "http",
        "ServerResponse",
        Lowering::Property,
        vec![Builtin {
            ir: "http.serverResponseConstructor",
            args: vec![],
            result: Type::Dyn,
            implementation: Implementation::Emitter("values"),
        }],
        "Stable native ServerResponse constructor and prototype identity for reflection",
        &["packages/compiler-rust/tests/native/dynamic_builtins.rs"],
    );
    response.access = Access::Property;
    let server = Api::native(
        "http",
        "createServer",
        Lowering::Direct,
        vec![
            Builtin {
                ir: "http.createServer",
                args: vec![],
                result: Type::Dyn,
                implementation: Implementation::Emitter("network"),
            },
            Builtin {
                ir: "http.createServerListener",
                args: vec![Type::Func {
                    rest: false,
                    params: vec![Type::Dyn, Type::Dyn],
                    ret: Box::new(Type::Void),
                }],
                result: Type::Dyn,
                implementation: Implementation::Emitter("network"),
            },
        ],
        "HTTP/1.1 server over the native net.Server: request listener, listen(port[, host][, callback]), address(), close(); requests expose method/url/headers/httpVersion and responses writeHead/setHeader/getHeader/removeHeader/write/end. Request bodies, upgrade and statusCode assignment are not ported",
        &["tests/corpus/rust-native-http-server/main.cjs"],
    );
    let secure_server = Api::native(
        "https",
        "createServer",
        Lowering::Direct,
        vec![
            Builtin {
                ir: "https.createServer",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::Emitter("network"),
            },
            Builtin {
                ir: "https.createServerListener",
                args: vec![
                    Type::Dyn,
                    Type::Func {
                        rest: false,
                        params: vec![Type::Dyn, Type::Dyn],
                        ret: Box::new(Type::Void),
                    },
                ],
                result: Type::Dyn,
                implementation: Implementation::Emitter("network"),
            },
        ],
        "HTTP/1.1 over TLS with a PEM certificate and private key as strings or buffers and an optional request listener. Client authentication is unsupported. Other TLS settings throw JSR1031.",
        &["tests/corpus/rust-native-https-server/main.cjs"],
    );
    let request = |module: &'static str| {
        Api::native(
            module,
            "request",
            Lowering::Direct,
            vec![Builtin {
                ir: if module == "https" {
                    "https.request"
                } else {
                    "http.request"
                },
                args: vec![Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::Emitter("network"),
            }],
            "Client request from a URL string/URL or an options object (protocol, hostname/host, port, path, method, headers, timeout, rejectUnauthorized, ca) with an optional response callback. ClientRequest supports response/error/close/timeout listeners, write, end, destroy([error]) and setTimeout; responses expose statusCode, statusMessage, headers and data/end/close/aborted/error. Other options, events and request(url, options) throw JSR1031",
            &["tests/corpus/rust-native-http-client/main.mjs"],
        )
    };
    vec![
        incoming,
        response,
        server,
        secure_server,
        request("http"),
        request("https"),
    ]
}
