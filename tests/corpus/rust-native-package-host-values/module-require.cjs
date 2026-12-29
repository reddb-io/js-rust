const load = module.require;
console.log(typeof load);
const m = module;
console.log(typeof m.exports, Object.keys(m).join());
