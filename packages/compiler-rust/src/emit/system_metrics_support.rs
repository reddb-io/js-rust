fn native_metric_object(fields: Vec<(&str, NativeValue)>) -> NativeValue {
    NativeValue::Object(runtime::Gc::new(NativeMap {
        null_prototype: false,
        symbol_properties: None,
        entries: fields
            .into_iter()
            .map(|(key, value)| (runtime::string(key), value))
            .collect(),
        hash_index: NativeHashIndex::default(),
    }))
}

fn native_process_cpu_usage() -> NativeValue {
    let (user, system) = runtime::process_cpu_usage();
    native_metric_object(vec![
        ("user", NativeValue::Number(user)),
        ("system", NativeValue::Number(system)),
    ])
}

fn native_os_cpus() -> NativeValue {
    let cpus = runtime::os_cpus()
        .into_iter()
        .map(|cpu| {
            let times = ["user", "nice", "sys", "idle", "irq"]
                .into_iter()
                .zip(cpu.times)
                .map(|(name, time)| (name, NativeValue::Number(time)))
                .collect();
            native_metric_object(vec![
                ("model", NativeValue::String(cpu.model)),
                ("speed", NativeValue::Number(cpu.speed)),
                ("times", native_metric_object(times)),
            ])
        })
        .collect();
    NativeValue::Array(runtime::array_new(cpus))
}
