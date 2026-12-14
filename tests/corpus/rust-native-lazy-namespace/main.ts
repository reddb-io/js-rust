// @rust-only
// @no-engine
let cache: typeof import("./counter.ts") | null = null;
async function get() {
    if (!cache) cache = await import("./counter.ts");
    return cache;
}
async function main() {
    const first = await get();
    const changed = first.increment();
    const second = await get();
    const current = second.read();
    console.log(changed, current, first === second);
}
main();
