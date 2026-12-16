thread_local! {
    static NATIVE_MATH: std::cell::RefCell<Option<NativeValue>> = const { std::cell::RefCell::new(None) };
}
fn native_math_value() -> NativeValue {
    NATIVE_MATH.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                let math = native_ordinary_object_construct(vec![]);
                for (index, name) in [
                    "abs", "floor", "ceil", "trunc", "sqrt", "cbrt", "log", "log2", "log10", "exp",
                    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "pow", "hypot", "random",
                    "round", "sign", "min", "max", "clz32", "imul", "fround",
                ]
                .iter()
                .enumerate()
                {
                    native_define_ordinary_data_descriptor(
                        &math,
                        &runtime::string(*name),
                        runtime::DataDescriptor {
                            value: Some(NativeValue::WebConstructor(80 + index as u8)),
                            writable: Some(true),
                            enumerable: Some(false),
                            configurable: Some(true),
                        },
                    );
                }
                for (key, value) in [
                    ("E", std::f64::consts::E),
                    ("LN2", std::f64::consts::LN_2),
                    ("LN10", std::f64::consts::LN_10),
                    ("LOG2E", std::f64::consts::LOG2_E),
                    ("LOG10E", std::f64::consts::LOG10_E),
                    ("PI", std::f64::consts::PI),
                    ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
                    ("SQRT2", std::f64::consts::SQRT_2),
                ] {
                    native_define_ordinary_data_descriptor(
                        &math,
                        &runtime::string(key),
                        runtime::DataDescriptor {
                            value: Some(NativeValue::Number(value)),
                            writable: Some(false),
                            enumerable: Some(false),
                            configurable: Some(false),
                        },
                    );
                }
                math
            })
            .clone()
    })
}
fn native_math_call(index: u8, args: Vec<NativeValue>) -> NativeValue {
    let number = |i| args.get(i).map(native_compare_number).unwrap_or(f64::NAN);
    let all = || runtime::array_new(args.iter().map(native_compare_number).collect::<Vec<_>>());
    let int = |i| number(i).trunc().rem_euclid(4294967296.0) as u32;
    NativeValue::Number(match index {
        80 => number(0).abs(),
        81 => number(0).floor(),
        82 => number(0).ceil(),
        83 => number(0).trunc(),
        84 => number(0).sqrt(),
        85 => number(0).cbrt(),
        86 => number(0).ln(),
        87 => number(0).log2(),
        88 => number(0).log10(),
        89 => number(0).exp(),
        90 => number(0).sin(),
        91 => number(0).cos(),
        92 => number(0).tan(),
        93 => number(0).asin(),
        94 => number(0).acos(),
        95 => number(0).atan(),
        96 => number(0).atan2(number(1)),
        97 => runtime::math_pow(number(0), number(1)),
        98 => runtime::math_hypot_array(&all()),
        99 => runtime::math_random(),
        100 => runtime::math_round(number(0)),
        101 => runtime::math_sign(number(0)),
        102 => runtime::math_min_array(&all()),
        103 => runtime::math_max_array(&all()),
        104 => int(0).leading_zeros() as f64,
        105 => int(0).wrapping_mul(int(1)) as i32 as f64,
        106 => number(0) as f32 as f64,
        _ => unreachable!(),
    })
}
