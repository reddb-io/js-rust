// @rust-only
// @no-engine
const { x: fallback = 1 } = { x: undefined };
const { x: { y } } = { x: { y: 2 } };
const { ['x']: computed } = { x: 3 };
const { x: decoded = 4 } = JSON.parse('{}');
const values: Record<string, string> = { x: 'x' };
const { ...rest } = values;
const { x: typed }: { x: number } = { x: 5 };
var { x: variable } = { x: 6 };
console.log(fallback, y, computed, decoded, rest.x, typed, variable);
