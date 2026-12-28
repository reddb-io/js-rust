var Client, box = {};
(() => { Client = class { config; constructor(config) { this.config = config; } }; })();
box["C"] = Client;
var __get = (from) => { const to = {}; for (let key of Object.getOwnPropertyNames(from)) Object.defineProperty(to, key, { get: () => from[key], enumerable: true }); return to; };
(() => {
  var { C: Client2 } = __get(box);
  var Sdk = class extends Client {
    constructor(...[configuration]) { super({ region: "local", ...configuration }); this.ready = true; }
    close() { return "closed " + this.ready + " " + this.config.region; }
  };
  box["S"] = Sdk;
})();
var S = box["S"];
var s = new S({ region: "eu" });
console.log("made");
console.log(s.close());
