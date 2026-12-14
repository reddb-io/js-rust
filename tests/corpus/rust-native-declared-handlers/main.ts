// @rust-only
// @no-engine
import * as calls from "./calls.js";
function register() {
    const handlers: calls.Table = {};
    handlers["unary"] = (call: calls.Unary<unknown>, reply: calls.Reply<unknown>) => {
        reply(call.request);
    };
    handlers["stream"] = (call: calls.Stream<unknown>, reply: calls.Reply<unknown>) => {
        reply(call.read());
    };
    handlers["cancel"] = (call: calls.Unary<unknown>) => {
        call.cancelled = true;
    };
    handlers["close"] = (call: calls.Stream<unknown>) => {
        console.log(call.read(), call.cancelled);
    };
    calls.invoke(handlers);
}
register();
