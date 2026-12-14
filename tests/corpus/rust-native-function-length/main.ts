// JavaScript counts parameters before the first initializer or rest parameter.
// TypeScript erases the receiver and retains optional positional parameters.
function optional(this: void, first: string, second?: number): string {
  return first;
}

function defaults(first: string, second = "d", third?: string): string {
  return first + second;
}

function rest(prefix: string, ...parts: string[]): string {
  return prefix + parts.join(",");
}

const arrow = (x = 1): number => x;

function inspect(fn: any): void {
  console.log(fn.name, fn.length);
}

inspect(optional);
inspect(defaults);
inspect(rest);
inspect(arrow);
const declaredLength = defaults.length;
console.log(optional.length, declaredLength, rest.length, arrow.length);
