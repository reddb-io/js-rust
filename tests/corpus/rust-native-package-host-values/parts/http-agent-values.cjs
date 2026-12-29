"use strict";
const http = require("http");
function make(Class, options) { return new Class(options); }
const agent = make(http.Agent, { keepAlive: true, maxSockets: 2 });
console.log(agent.keepAlive, agent.maxSockets, agent.getName({ host: "x", port: 2 }));
class Quiet extends http.Agent {
  addRequest(request, options) { return "quiet " + options.path; }
}
const quiet = make(Quiet, undefined);
console.log(quiet.addRequest({}, { path: "/p" }), quiet.maxFreeSockets);
quiet.on("free", (socket) => console.log("free", socket));
quiet.emit("free", 7);
