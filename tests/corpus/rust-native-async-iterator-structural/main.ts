// @rust-only
// @no-engine
async function main() {
    const state = {
        n: 0,
        async next() {
            this.n++;
            return { value: this.n, done: false as const };
        },
    };
    const iterator: AsyncIterator<number> = state;
    console.log((await iterator.next()).value, state.n, iterator === state);
    console.log(typeof iterator.return, (await iterator.next()).value);
}
main();
