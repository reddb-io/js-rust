fn native_node_os_call(name: &str, _: NativeValue, _: Vec<NativeValue>) -> NativeValue {
    if name == "type" {
        return NativeValue::String(runtime::os_type());
    }
    let mut interfaces: Vec<(runtime::JsString, Vec<NativeValue>)> = Vec::new();
    for row in runtime::os_network_interfaces() {
        let mut fields = vec![
            (runtime::string("address"), NativeValue::String(row.address)),
            (runtime::string("netmask"), NativeValue::String(row.netmask)),
            (runtime::string("family"), NativeValue::String(row.family)),
            (runtime::string("mac"), NativeValue::String(row.mac)),
            (runtime::string("internal"), NativeValue::Boolean(row.internal)),
            (runtime::string("cidr"), row.cidr.map_or(NativeValue::Null, NativeValue::String)),
        ];
        if row.ipv6 {
            fields.push((runtime::string("scopeid"), NativeValue::Number(row.scopeid)));
        }
        let address = native_literal_object(fields);
        match interfaces.iter_mut().find(|(name, _)| *name == row.name) {
            Some((_, addresses)) => addresses.push(address),
            None => interfaces.push((row.name, vec![address])),
        }
    }
    native_literal_object(
        interfaces
            .into_iter()
            .map(|(name, addresses)| (name, NativeValue::Array(runtime::array_new(addresses))))
            .collect(),
    )
}
