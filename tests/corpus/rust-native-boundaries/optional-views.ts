// @rust-only
// @no-engine
function optional(value: { width: number }): { width?: number } { return value; }
const source = { width: 1 };
const alias = optional(source);
console.log(alias.width === 1, alias === source);
source.width = 2;
console.log(alias.width);
