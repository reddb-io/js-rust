// @rust-only
// @no-engine
import { collect } from './factory.js';
class Item {
    name: string;
    constructor(name: string) { this.name = name; }
    get [Symbol.toStringTag](): string { return 'Item'; }
}
const result = collect(() => new Item('hello'));
console.log(result[0].name, result[0] === result[1], result[1][Symbol.toStringTag]);
