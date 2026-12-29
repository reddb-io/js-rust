// The own properties of an operating system error. The runtime reports one as
// a message in Node's form; its parts are the values Node also stores.
fn native_system_error_number(code: &str) -> Option<f64> {
    // libuv keeps a range of its own for name resolution and for Windows.
    let resolver = match code {
        "EAI_AGAIN" => Some(-3001.0),
        "EAI_FAIL" => Some(-3004.0),
        "EAI_FAMILY" => Some(-3005.0),
        "ENOTFOUND" => Some(-3008.0),
        _ => None,
    };
    if resolver.is_some() {
        return resolver;
    }
    let (linux, darwin, windows) = match code {
        "EPERM" => (1, 1, 4048),
        "ENOENT" => (2, 2, 4058),
        "ESRCH" => (3, 3, 4040),
        "EINTR" => (4, 4, 4072),
        "EIO" => (5, 5, 4070),
        "E2BIG" => (7, 7, 4093),
        "EBADF" => (9, 9, 4083),
        "EAGAIN" => (11, 35, 4088),
        "ENOMEM" => (12, 12, 4057),
        "EACCES" => (13, 13, 4092),
        "EBUSY" => (16, 16, 4082),
        "EEXIST" => (17, 17, 4075),
        "EXDEV" => (18, 18, 4037),
        "ENOTDIR" => (20, 20, 4052),
        "EISDIR" => (21, 21, 4068),
        "EINVAL" => (22, 22, 4071),
        "ENFILE" => (23, 23, 4061),
        "EMFILE" => (24, 24, 4066),
        "EFBIG" => (27, 27, 4036),
        "ENOSPC" => (28, 28, 4055),
        "ESPIPE" => (29, 29, 4041),
        "EROFS" => (30, 30, 4043),
        "EPIPE" => (32, 32, 4047),
        "ENAMETOOLONG" => (36, 63, 4064),
        "ENOTEMPTY" => (39, 66, 4051),
        "ELOOP" => (40, 62, 4067),
        "EADDRINUSE" => (98, 48, 4091),
        "EADDRNOTAVAIL" => (99, 49, 4090),
        "ENETUNREACH" => (101, 51, 4062),
        "ECONNABORTED" => (103, 53, 4079),
        "ECONNRESET" => (104, 54, 4077),
        "ENOBUFS" => (105, 55, 4060),
        "EISCONN" => (106, 56, 4069),
        "ENOTCONN" => (107, 57, 4053),
        "ETIMEDOUT" => (110, 60, 4039),
        "ECONNREFUSED" => (111, 61, 4078),
        "EHOSTUNREACH" => (113, 65, 4073),
        _ => return None,
    };
    let number = if cfg!(windows) {
        windows
    } else if cfg!(target_vendor = "apple") {
        darwin
    } else {
        linux
    };
    Some(-f64::from(number))
}

fn native_system_error_fields(
    code: &runtime::JsString,
    message: &runtime::JsString,
) -> Vec<(runtime::JsString, NativeValue)> {
    let text = |value: &str| NativeValue::String(runtime::string(value));
    let field = |name: &str, value: NativeValue| (runtime::string(name), value);
    let only_code = || vec![field("code", NativeValue::String(code.clone()))];
    let (Some(name), Some(message)) = (code.well_formed_utf8(), message.well_formed_utf8()) else {
        return only_code();
    };
    let zlib = match name {
        "Z_NEED_DICT" => Some(2.0),
        "Z_STREAM_ERROR" => Some(-2.0),
        "Z_DATA_ERROR" => Some(-3.0),
        "Z_MEM_ERROR" => Some(-4.0),
        "Z_BUF_ERROR" => Some(-5.0),
        _ => None,
    };
    if let Some(number) = zlib {
        return vec![
            field("errno", NativeValue::Number(number)),
            field("code", NativeValue::String(code.clone())),
        ];
    }
    let Some(number) = native_system_error_number(name) else {
        return only_code();
    };
    let mut fields = vec![
        field("errno", NativeValue::Number(number)),
        field("code", NativeValue::String(code.clone())),
    ];
    // `ENOENT: no such file or directory, open 'a'` and
    // `EXDEV: cross-device link not permitted, rename 'a' -> 'b'`.
    if let Some(rest) = message.strip_prefix(name).and_then(|rest| rest.strip_prefix(": ")) {
        let Some((_, operation)) = rest.split_once(", ") else {
            return only_code();
        };
        let Some((syscall, paths)) = operation.split_once(" '") else {
            fields.push(field("syscall", text(operation)));
            return fields;
        };
        fields.push(field("syscall", text(syscall)));
        let paths = paths.strip_suffix('\'').unwrap_or(paths);
        match paths.split_once("' -> '") {
            Some((path, dest)) => {
                fields.push(field("path", text(path)));
                fields.push(field("dest", text(dest)));
            }
            None => fields.push(field("path", text(paths))),
        }
        return fields;
    }
    // `spawn missing ENOENT`: the command is part of the operation's name.
    if let Some(command) = message.strip_suffix(name).and_then(|rest| rest.strip_suffix(' '))
        && let Some((_, path)) = command.split_once(' ')
        && (command.starts_with("spawn ") || command.starts_with("spawnSync "))
    {
        fields.push(field("syscall", text(command)));
        fields.push(field("path", text(path)));
        return fields;
    }
    let Some((syscall, rest)) = message.split_once(' ') else {
        return only_code();
    };
    let Some(rest) = rest.strip_prefix(name) else {
        return only_code();
    };
    // `listen EADDRINUSE: address already in use :::80` describes the code.
    if rest.starts_with(": ") {
        fields.swap(0, 1);
    }
    fields.push(field("syscall", text(syscall)));
    // The endpoint a failed connection started from follows the remote one.
    let rest = rest.split_once(" - Local ").map_or(rest, |(remote, _)| remote);
    let target = rest.rsplit(' ').next().unwrap_or_default();
    if target.is_empty() {
        return fields;
    }
    if syscall == "getaddrinfo" {
        fields.push(field("hostname", text(target)));
        return fields;
    }
    match target.rsplit_once(':').map(|(host, port)| (host, port.parse::<u16>())) {
        Some((address, Ok(port))) => {
            fields.push(field("address", text(address)));
            fields.push(field("port", NativeValue::Number(f64::from(port))));
        }
        _ => fields.push(field("address", text(target))),
    }
    fields
}
