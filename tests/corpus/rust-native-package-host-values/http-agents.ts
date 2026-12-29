import * as http from "node:http";
import { Agent as SecureAgent, globalAgent } from "node:https";

interface Pool { agent: http.Agent; label: string }

const pool: Pool = { agent: new http.Agent({ keepAlive: true, maxSockets: 8 }), label: "main" };
const limit: number = pool.agent.maxSockets;
console.log(pool.label, limit, pool.agent.maxFreeSockets, pool.agent.maxTotalSockets);
const secure = new SecureAgent({ maxSockets: 2 });
secure.maxSockets = 6;
console.log(secure.maxSockets, secure.getName({ host: "a", port: 443 }), secure.options.maxSockets);
console.log(Object.keys(secure.sockets).length, globalAgent.maxSockets);
class Named extends http.Agent {
  readonly label: string;
  constructor(label: string, options?: http.AgentOptions) { super(options); this.label = label; }
  describe(): string { return `${this.label}:${this.maxSockets}`; }
}
console.log(new Named("n", { maxSockets: 3 }).describe());
pool.agent.destroy();
