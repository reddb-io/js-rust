// @rust-only
// @no-engine
type UnaryCall = { request: string; cancelled: boolean };
type ReadCall = { read: () => string; cancelled: boolean };
type Reply = (value: string) => void;
type Handler =
    | ((call: UnaryCall, reply: Reply) => void)
    | ((call: ReadCall, reply: Reply) => void)
    | ((call: UnaryCall) => void)
    | ((call: ReadCall) => void);
const handlers: Record<string, Handler> = {};
handlers["unary"] = (call: { request: string; cancelled: boolean }, reply: Reply) => {
    reply(call.request);
};
handlers["stream"] = (call: { read: () => string; cancelled: boolean }, reply: Reply) => {
    reply(call.read());
};
handlers["cancel"] = (call: { request: string; cancelled: boolean }) => {
    call.cancelled = true;
};
handlers["close"] = (call: { read: () => string; cancelled: boolean }) => {
    console.log(call.read(), call.cancelled);
};
const unary: UnaryCall = { request: "first", cancelled: false };
const stream: ReadCall = { read: () => "second", cancelled: false };
const reply = (value: string) => console.log(value);
const table: any = handlers;
table.unary(unary, reply);
table.stream(stream, reply);
table.cancel(unary);
table.close(stream);
console.log(unary.cancelled);
