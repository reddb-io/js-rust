// @rust-only
// @no-engine
async function pick(key: string, enabled: boolean): Promise<string> {
    if (enabled) {
        const value = await Promise.resolve('got');
        switch (key) {
            case 'a': return value + '-a';
            case 'b': return value + '-b';
            case 'c': return value + '-c';
            default: break;
        }
    }
    await Promise.resolve();
    return 'tail';
}
async function main() {
    for (const key of ['a', 'b', 'c', 'other']) console.log(await pick(key, true));
    console.log(await pick('a', false));
}
main();
