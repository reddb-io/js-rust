export class Pipe {
  async start() { this.onmessage?.("ready"); }
  async close() { this.onmessage?.("closed"); }
}
export class Protocol {
  async connect(transport) {
    this.current = transport;
    transport.onmessage = (value) => console.log("message", value);
    await transport.start();
  }
  transport() { return this.current; }
}
export class Client extends Protocol {
  async connect(transport) {
    await super.connect(transport);
    if (!transport.sessionId) transport.setVersion?.("v1");
  }
}
