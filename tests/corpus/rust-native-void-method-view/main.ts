// @rust-only
// @no-engine
type Listener = (...args: any[]) => void;
type Call = { cancelled: boolean; on: (event: string, listener: Listener) => void };
type Channel = {
  cancelled: boolean;
  id: number;
  on: (event: string, listener: Listener) => number;
};
function register(call: Call) {
  call.on("close", () => { call.cancelled = true; });
  return call;
}
const channel: Channel = {
  id: 7,
  cancelled: false,
  on: (event, listener) => {
    console.log(event);
    listener();
    return 42;
  },
};
console.log(register(channel) === channel, channel.cancelled);
console.log(channel.on("read", () => {}));
