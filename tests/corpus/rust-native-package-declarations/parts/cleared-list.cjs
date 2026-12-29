function f(clear) { let list = [1, 2]; if (clear) list = null; const all = { list }; return all.list ? all.list.length : -1; }
console.log(f(false), f(true));
const state = { active: true, label: "x" };
function stop() { state.active = null; state.label = undefined; }
stop();
const copy = { ...state, n: 1 };
console.log(JSON.stringify(copy), [state.label].length, typeof state.active);
