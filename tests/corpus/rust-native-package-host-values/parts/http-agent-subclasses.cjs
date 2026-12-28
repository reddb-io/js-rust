"use strict";
var __importStar = (mod) => {
  if (mod && mod.__esModule) return mod;
  var result = {};
  if (mod != null) for (var k in mod) if (k !== "default" && Object.prototype.hasOwnProperty.call(mod, k)) result[k] = mod[k];
  result["default"] = mod;
  return result;
};
const net = __importStar(require("net"));
const http = __importStar(require("http"));
const https_1 = require("https");
const INTERNAL = Symbol("AgentBaseInternalState");
class Agent extends http.Agent {
  constructor(opts) {
    super(opts);
    this[INTERNAL] = {};
  }
  isSecureEndpoint(options) {
    if (options) {
      if (typeof options.secureEndpoint === "boolean") return options.secureEndpoint;
      if (typeof options.protocol === "string") return options.protocol === "https:";
    }
    const { stack } = new Error();
    if (typeof stack !== "string") return false;
    return stack.split("\n").some((l) => l.indexOf("(https.js:") !== -1 || l.indexOf("node:https:") !== -1);
  }
  incrementSockets(name) {
    if (this.maxSockets === Infinity && this.maxTotalSockets === Infinity) return null;
    if (!this.sockets[name]) this.sockets[name] = [];
    const fakeSocket = new net.Socket({ writable: false });
    this.sockets[name].push(fakeSocket);
    this.totalSocketCount++;
    return fakeSocket;
  }
  decrementSockets(name, socket) {
    if (!this.sockets[name] || socket === null) return;
    const sockets = this.sockets[name];
    const index = sockets.indexOf(socket);
    if (index !== -1) {
      sockets.splice(index, 1);
      this.totalSocketCount--;
      if (sockets.length === 0) delete this.sockets[name];
    }
  }
  getName(options) {
    const secureEndpoint = this.isSecureEndpoint(options);
    if (secureEndpoint) return https_1.Agent.prototype.getName.call(this, options);
    return super.getName(options);
  }
  createSocket(req, options, cb) {
    const connectOpts = { ...options, secureEndpoint: this.isSecureEndpoint(options) };
    const name = this.getName(connectOpts);
    const fakeSocket = this.incrementSockets(name);
    Promise.resolve().then(() => this.connect(req, connectOpts)).then((socket) => {
      this.decrementSockets(name, fakeSocket);
      if (socket instanceof http.Agent) {
        try { return socket.addRequest(req, connectOpts); } catch (err) { return cb(err); }
      }
      this[INTERNAL].currentSocket = socket;
      super.createSocket(req, options, cb);
    }, (err) => {
      this.decrementSockets(name, fakeSocket);
      cb(err);
    });
  }
  createConnection() {
    const socket = this[INTERNAL].currentSocket;
    this[INTERNAL].currentSocket = undefined;
    if (!socket) throw new Error("No socket was returned in the `connect()` function");
    return socket;
  }
  get defaultPort() { return this[INTERNAL].defaultPort ?? (this.protocol === "https:" ? 443 : 80); }
  set defaultPort(v) { if (this[INTERNAL]) this[INTERNAL].defaultPort = v; }
  get protocol() { return this[INTERNAL].protocol ?? (this.isSecureEndpoint() ? "https:" : "http:"); }
  set protocol(v) { if (this[INTERNAL]) this[INTERNAL].protocol = v; }
}
class HttpsProxyAgent extends Agent {
  constructor(proxy, opts) {
    super(opts);
    this.options = { path: undefined };
    this.proxy = typeof proxy === "string" ? new URL(proxy) : proxy;
    this.proxyHeaders = opts?.headers ?? {};
    const host = (this.proxy.hostname || this.proxy.host).replace(/^\[|\]$/g, "");
    const port = this.proxy.port ? parseInt(this.proxy.port, 10) : this.proxy.protocol === "https:" ? 443 : 80;
    this.connectOpts = { ALPNProtocols: ["http/1.1"], host, port };
  }
  async connect(req, opts) {
    if (!opts.host) throw new TypeError('No "host" provided');
    return new http.Agent();
  }
}
class ProxyAgent extends Agent {
  constructor(opts) {
    super(opts);
    this.cache = new Map();
    this.connectOpts = opts;
    this.httpAgent = opts?.httpAgent || new http.Agent(opts);
    this.httpsAgent = opts?.httpsAgent || new https_1.Agent(opts);
  }
  destroy() {
    for (const agent of this.cache.values()) agent.destroy();
    super.destroy();
  }
}
const agent = new HttpsProxyAgent("http://proxy.local:3128", { keepAlive: true, maxSockets: 4 });
console.log(agent.defaultPort, agent.protocol, agent.keepAlive, agent.maxSockets, agent.connectOpts.host, agent.connectOpts.port);
agent.protocol = "https:";
console.log(agent.defaultPort, agent.protocol);
console.log(agent.getName({ host: "a", port: 1, secureEndpoint: false }), agent.getName({ host: "a", port: 1, protocol: "https:" }));
console.log(agent instanceof http.Agent, agent instanceof Agent, agent instanceof https_1.Agent);
agent.createSocket({}, { port: 1 }, (error) => console.log("failed", error.message, agent.totalSocketCount, Object.keys(agent.sockets).length));
console.log(agent.totalSocketCount, Object.keys(agent.sockets).length);
const proxy = new ProxyAgent({ keepAlive: true });
console.log(proxy.httpAgent.keepAlive, proxy.httpsAgent.defaultPort, proxy.cache.size);
proxy.destroy();
