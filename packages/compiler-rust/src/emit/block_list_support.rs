// Rules have no GC edges. Normalize IPv4 into its mapped IPv6 interval so
// checks across families use the same comparison as checks within a family.
type NativeBlockList = std::rc::Rc<std::cell::RefCell<Vec<(u128, u128, String)>>>;

fn native_block_list_key(key: &runtime::JsString) -> bool {
    matches!(key.well_formed_utf8(), Some("addAddress" | "addRange" | "addSubnet" | "check" | "rules"))
}

fn native_block_list_get(list: NativeBlockList, key: runtime::JsString) -> NativeValue {
    match key.well_formed_utf8() {
        Some("addAddress") => NativeValue::BlockListMethod(0),
        Some("addRange") => NativeValue::BlockListMethod(1),
        Some("addSubnet") => NativeValue::BlockListMethod(2),
        Some("check") => NativeValue::BlockListMethod(3),
        Some("rules") => NativeValue::Array(runtime::array_new(list.borrow().iter().rev()
            .map(|(_, _, rule)| NativeValue::String(runtime::string(rule))).collect())),
        _ => native_value_missing_kind(&key, "BlockList"),
    }
}

fn native_block_list_call(receiver: NativeValue, method: u8, args: Vec<NativeValue>) -> NativeValue {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let NativeValue::BlockList(list) = receiver else {
        runtime::throw_type_error_code("Value of this must be of type net.BlockList".into(), "ERR_INVALID_THIS")
    };
    let family = match args.get(if matches!(method, 1 | 2) { 2 } else { 1 }) {
        None | Some(NativeValue::Undefined) => "IPv4",
        Some(NativeValue::String(s)) if s.well_formed_utf8().is_some_and(|v| v.eq_ignore_ascii_case("ipv4")) => "IPv4",
        Some(NativeValue::String(s)) if s.well_formed_utf8().is_some_and(|v| v.eq_ignore_ascii_case("ipv6")) => "IPv6",
        Some(NativeValue::String(_)) if method == 3 => return NativeValue::Boolean(false),
        Some(NativeValue::String(_)) => runtime::throw_type_error_code("Invalid address family".into(), "ERR_INVALID_ARG_VALUE"),
        _ => runtime::throw_type_error_code("Address family must be a string".into(), "ERR_INVALID_ARG_TYPE"),
    };
    let address = |index: usize| -> Option<(u128, IpAddr)> {
        let Some(NativeValue::String(text)) = args.get(index) else {
            runtime::throw_type_error_code("Address must be a string".into(), "ERR_INVALID_ARG_TYPE")
        };
        let text = text.well_formed_utf8().unwrap_or("");
        let parsed = if family == "IPv4" {
            text.parse::<Ipv4Addr>().ok().map(|ip| (u128::from(ip.to_ipv6_mapped()), IpAddr::V4(ip)))
        } else {
            text.parse::<Ipv6Addr>().ok().map(|ip| (u128::from(ip), IpAddr::V6(ip)))
        };
        if parsed.is_none() && method != 3 {
            runtime::throw_error_code("Invalid socket address".into(), "ERR_INVALID_ADDRESS")
        }
        parsed
    };
    let Some((start, ip)) = address(0) else { return NativeValue::Boolean(false) };
    let rule = match method {
        0 => (start, start, format!("Address: {family} {ip}")),
        1 => {
            let (end, last) = address(1).unwrap();
            if end < start {
                runtime::throw_type_error_code("Invalid address range".into(), "ERR_INVALID_ARG_VALUE")
            }
            (start, end, format!("Range: {family} {ip}-{last}"))
        }
        2 => {
            let Some(NativeValue::Number(prefix)) = args.get(1) else {
                runtime::throw_type_error_code("Prefix must be a number".into(), "ERR_INVALID_ARG_TYPE")
            };
            let bits = if family == "IPv4" { 32 } else { 128 };
            if prefix.fract() != 0.0 || !(0.0..=bits as f64).contains(prefix) {
                runtime::throw_range_error_code("The value of prefix is out of range".into(), "ERR_OUT_OF_RANGE")
            }
            let prefix = *prefix as u32;
            let mask = u128::MAX.checked_shl(bits - prefix).unwrap_or(0);
            (start & mask, start | !mask, format!("Subnet: {family} {ip}/{prefix}"))
        }
        _ => return NativeValue::Boolean(list.borrow().iter().any(|(lo, hi, _)| *lo <= start && start <= *hi)),
    };
    list.borrow_mut().push(rule);
    NativeValue::Undefined
}
