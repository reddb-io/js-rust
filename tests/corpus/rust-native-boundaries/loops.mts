// @ts-nocheck
// @rust-only
// @no-engine
let count = 0;
outer: while (true) { count++; break outer; }
again: while (count < 3) { count++; continue again; }
do { count++; break; } while (false);
while (true) { switch (1) { case 1: count++; break; } break; }
while (true) { const f = () => value; let value = 1; console.log(count, f()); break; }
