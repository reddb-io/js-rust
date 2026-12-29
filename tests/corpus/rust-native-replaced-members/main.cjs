// Functions of `process` that a program replaces.
if (process.chdir) {
  const chdir = process.chdir; let calls = 0;
  process.chdir = function (d) { calls++; return chdir.call(process, d); };
  if (Object.setPrototypeOf) Object.setPrototypeOf(process.chdir, chdir);
  process.chdir("/"); console.log(process.cwd(), calls, process.chdir === chdir, Object.getPrototypeOf(process.chdir) === chdir, process.chdir.name);
}
const cwd = process.cwd; let n = null; process.cwd = function () { if (!n) n = cwd.call(process); return n; };
process.chdir("/usr"); console.log(process.cwd()); process.chdir("/"); console.log(process.cwd(), cwd.call(process));
for (const bad of [undefined, 5, {}]) try { cwd.name; process.chdir(bad); } catch (e) { console.log(e.name, e.code, e.message); }
const mask = process.umask; process.umask = function (m) { return m === undefined ? mask.call(process) : mask.call(process, m); };
const old = process.umask(0o77); console.log(process.umask() === 0o77, process.umask(old) === 0o77);
