// @rust-only
// @no-engine
type Entry = { data: number };
async function* stream(): AsyncGenerator<Entry, void, undefined> {
    try { yield { data: 3 }; yield { data: 7 }; }
    finally { console.log('closed'); }
}
async function consume(result: AsyncGenerator<Entry, void, undefined> | { errors: string[] }) {
    if ('errors' in result) { console.log('error', result.errors.length); return; }
    const subscriptions = new Map<string, { iterator: AsyncIterator<unknown> }>();
    subscriptions.set('first', { iterator: result as AsyncIterator<unknown> });
    const iterator = subscriptions.get('first')!.iterator;
    console.log(iterator === result, JSON.stringify(await iterator.next()));
    console.log(JSON.stringify(await result.next()));
    console.log(JSON.stringify(await iterator.return!()));
}
async function main() {
    await consume({ errors: ['invalid'] });
    await consume(stream());
}
main();
