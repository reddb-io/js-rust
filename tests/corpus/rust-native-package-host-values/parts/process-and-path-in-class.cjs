const path = require("node:path");
class F { constructor(p) { this.p = p; } get session() { return this.p.login_session; } path() { const d = process.env.NOPE ?? path.join("a", "b"); const b = Buffer.from(this.session, "utf8"); return path.join(d, `${b.toString("hex")}.json`); }
 async load() { const p = this.path(); try { const data = await require("fs").promises.readFile(p, "utf8"); return JSON.parse(data); } catch (e) { throw new Error(`Failed ${p}: ${String(e)}`); } } }
const profiles = JSON.parse('{"p":{"login_session":"abc"}}');
new F(profiles.p).load().catch((e) => console.log(e.message));
