class Hub {
  constructor() {
    this.relay = null;
    const emit = console.log.bind(console, "connection");
    this.relay = (client) => emit(client, "via");
  }
  send(x) { if (this.relay) this.relay(x); }
  stop() { this.relay = null; }
}
const hub = new Hub();
hub.relay("ada");
hub.send("bob");
hub.stop();
hub.send("eve");
const plain = { cb: null, set(f) { this.cb = f; }, n: 4 };
plain.set(function (x) { return this.n + x; });
console.log(plain.cb(3));
try { hub.relay("zed"); } catch (error) { console.log(error.name, error.message); }
