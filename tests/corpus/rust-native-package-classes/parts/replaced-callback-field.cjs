class Hub {
  constructor() {
    this.relay = null;
    this.relay = (client) => console.log(client, "via");
  }
}
const hub = new Hub();
hub.relay("ada");
