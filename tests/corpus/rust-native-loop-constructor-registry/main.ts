class Base {
  readonly value: string;
  constructor(value: string) { this.value = value; }
  get pattern(): string { return "other"; }
}
class A extends Base {
  get pattern(): string { return "a"; }
}
class B extends Base {}
type Ctor = new (value: string) => Base;
interface Entry { name: string; constructor: Ctor; }
const registry: Entry[] = [{ name: "entry", constructor: A }, { name: "generic", constructor: B }];
function findExtractor(key: string, value: string, generic = true): Base | null {
  for (const { constructor: C } of registry) {
    if (!generic && C === B) continue;
    const result = new C(value);
    if (result.pattern === key) return result;
  }
  return null;
}
console.log(findExtractor("a", "first")?.value, findExtractor("other", "second")?.value, findExtractor("other", "x", false) === null);
