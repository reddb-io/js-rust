var __importStar = (mod) => {
  if (mod && mod.__esModule) return mod;
  var result = {};
  if (mod != null) { for (var k in mod) if (k !== "default" && Object.prototype.hasOwnProperty.call(mod, k)) result[k] = mod[k]; }
  result["default"] = mod;
  return result;
};
var http = __importStar(require("http"));
var INTERNAL = Symbol("AgentBaseInternalState");
var Agent = class extends http.Agent {
  constructor(opts) { super(opts); this[INTERNAL] = {}; }
  get protocol() { return this[INTERNAL].protocol ?? "http:"; }
  set protocol(v) { if (this[INTERNAL]) this[INTERNAL].protocol = v; }
  isSecureEndpoint(options) { return Boolean(options && options.protocol === "https:"); }
};
const agent = new Agent({ keepAlive: true, maxSockets: 7 });
console.log(agent instanceof http.Agent, agent instanceof Agent, agent.protocol, agent.maxSockets, agent.keepAlive, agent.isSecureEndpoint({ protocol: "https:" }));
agent.protocol = "https:";
console.log(agent.protocol);
agent.destroy();
