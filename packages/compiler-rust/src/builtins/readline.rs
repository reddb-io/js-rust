use super::*;

pub(super) fn apis() -> Vec<Api> {
    let mut entries = vec![Api::native(
        "readline",
        "createInterface",
        Lowering::Direct,
        vec![Builtin {
            ir: "readline.createInterface",
            args: vec![Type::Dyn],
            result: Type::Dyn,
            implementation: Implementation::NativeHelper("native_readline_create"),
        }],
        "A native process-stdin/process-stdout interface with question(callback), line and close listeners and close(). Alternate streams, completers, history and terminal editing remain fenced",
        &["tests/corpus/5143-readline-question.ts"],
    )];
    entries.push(Api::native(
        "readline",
        "emitKeypressEvents",
        Lowering::Direct,
        vec![Builtin {
            ir: "readline.emitKeypressEvents",
            args: vec![Type::Dyn],
            result: Type::Void,
            implementation: Implementation::NativeHelper("native_readline_keypress"),
        }],
        "Keypress events for process.stdin with printable text, basic control keys and navigation sequences",
        &["tests/corpus/rust-native-stdin-keypress/main.ts"],
    ));
    let control = |ir, args, helper| Builtin {
        ir,
        args,
        result: Type::Bool,
        implementation: Implementation::NativeHelper(helper),
    };
    for (member, operations) in [
        (
            "cursorTo",
            vec![
                control(
                    "readline.cursorTo",
                    vec![Type::Dyn, Type::F64],
                    "native_readline_cursor_to",
                ),
                control(
                    "readline.cursorToXY",
                    vec![Type::Dyn, Type::F64, Type::F64],
                    "native_readline_cursor_xy",
                ),
            ],
        ),
        (
            "moveCursor",
            vec![control(
                "readline.moveCursor",
                vec![Type::Dyn, Type::F64, Type::F64],
                "native_readline_move_cursor",
            )],
        ),
        (
            "clearLine",
            vec![control(
                "readline.clearLine",
                vec![Type::Dyn, Type::F64],
                "native_readline_clear_line",
            )],
        ),
        (
            "clearScreenDown",
            vec![control(
                "readline.clearScreenDown",
                vec![Type::Dyn],
                "native_readline_clear_down",
            )],
        ),
    ] {
        entries.push(Api::native(
            "readline",
            member,
            Lowering::Direct,
            operations,
            "Terminal controls on writable streams with numeric positions and no completion callback",
            &["tests/corpus/rust-native-terminal-controls/main.ts"],
        ));
    }
    entries
}
