"use strict";
const http = require("http");
const https = require("https");
const { EventEmitter } = require("events");
const show = (agent) => [agent.defaultPort, agent.protocol, agent.keepAlive, agent.keepAliveMsecs, agent.maxSockets, agent.maxFreeSockets, agent.scheduling, agent.maxTotalSockets, agent.totalSocketCount].join(" ");
const plain = new http.Agent();
console.log(show(plain));
const tuned = new https.Agent({ keepAlive: true, maxSockets: 5, maxTotalSockets: 9, scheduling: "fifo", port: 1 });
console.log(show(tuned), tuned.maxCachedSessions);
console.log(tuned instanceof http.Agent, tuned instanceof https.Agent, plain instanceof https.Agent, plain instanceof EventEmitter);
console.log(plain.getName({ host: "example.com", port: 80 }), plain.getName(), plain.getName({ family: 6, localAddress: "1.2.3.4", socketPath: "/tmp/s" }));
console.log(tuned.getName({ host: "example.com", port: 443, servername: "other", rejectUnauthorized: false, ciphers: "A:B" }));
console.log(http.Agent.prototype.getName.call(tuned, { host: "h" }));
console.log(Object.keys(plain.sockets).length, Object.getPrototypeOf(plain.sockets) === null, Object.keys(tuned.options).join());
console.log(tuned.options.path, tuned.options.noDelay, plain.options.noDelay);
plain.maxSockets = 3;
plain.custom = "x";
console.log(plain.maxSockets, plain.custom, "custom" in plain);
for (const options of [{ scheduling: "random" }, { maxTotalSockets: 0 }, { maxTotalSockets: "5" }]) {
  try { new http.Agent(options); console.log("made"); } catch (error) { console.log(error.name, error.code, error.message); }
}
plain.destroy();
console.log(plain.destroy());
