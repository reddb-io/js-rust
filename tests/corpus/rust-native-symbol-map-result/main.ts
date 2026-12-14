// @rust-only
// @no-engine
class Entry {
    key: string;
    constructor(key: string) { this.key = key; }
    get [Symbol.toStringTag](): string { return 'Entry'; }
}
const source = { a: 'first', b: 'second' };
const entries = Object.entries(source).map(([key, value]) => new Entry(key + value));
console.log(entries.length, entries[0].key, entries[1].key);
console.log(entries[1][Symbol.toStringTag]);
