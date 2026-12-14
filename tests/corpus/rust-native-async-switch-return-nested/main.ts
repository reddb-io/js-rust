// @rust-only
// @no-engine
async function choose(key: string, skip: boolean): Promise<number> {
    const n = await Promise.resolve(7);
    switch (key) {
        case 'left':
            if (skip) break;
        case 'right':
            return n;
    }
    return await Promise.resolve(9);
}
async function main() {
    console.log(await choose('left', true), await choose('left', false));
    console.log(await choose('right', true), await choose('miss', false));
}
main();
