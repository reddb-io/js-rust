// Writes seen from a closure: before it, after it, nested, in patterns and loops.
function before() { let a = "x"; a = "y"; const f = () => a.length; return f(); }
function after() { let a = "x"; const f = () => (a == null ? "none" : a.length); a = null; return f(); }
function nested() { let a = "x"; const g = () => { a = undefined; }; const f = () => (a === undefined ? "gone" : a.length); g(); return f(); }
function pattern() { let a = "x", b = "yy"; const f = () => [a, b].join(); [a, b] = [b, a]; return f(); }
function updates() { let n = 1; const f = () => n; n++; n += 5; n ||= 3; n &&= 9; return f(); }
function rebinds() { let s = new Set([3]); s = [...s, 4]; return s.length; }
function kinds(flag) { var v; if (flag) v = [1, 2]; else v = Buffer.from("abc"); return v.length; }
function shadow() { let a = "outer"; { let a = 5; a = a + 1; } const f = () => a.toUpperCase(); { let a = null; a = "inner"; } return f(); }
console.log(before(), after(), nested(), pattern(), updates(), rebinds(), kinds(true), kinds(false), shadow());
