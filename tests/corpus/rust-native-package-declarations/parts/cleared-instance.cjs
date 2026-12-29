class Node1 { constructor(v) { this.v = v; } }
function f(clear) { let node = new Node1(3); const get = () => node; if (clear) node = null; const box = { node: get() }; return box.node ? box.node.v : "none"; }
console.log(f(false), f(true));
