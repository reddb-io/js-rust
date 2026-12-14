// @rust-only
// @no-engine
import { read } from "./counter.ts";
let cache: typeof import("./counter.ts") | null = null;
async function get() {
    if (!cache) cache = await import("./counter.ts");
    return cache;
}
async function main() {
    console.log(read());
    const first = await get();
    const changed = first.increment();
    const second = await get();
    const current = second.count;
    console.log(changed, current, read(), first === second);
}
main();
