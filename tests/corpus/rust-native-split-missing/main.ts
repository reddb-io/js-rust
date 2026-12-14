// @rust-only
// @no-engine
const input = "one\n# two\n\nthree";
const separator = /\n(?=##?\s)|(\n\n+)/g;
separator.lastIndex = 4;
const parts = input.split(separator);
console.log(parts.length, parts[1] === undefined, Object.hasOwn(parts, 1), separator.lastIndex);
console.log(parts.filter(s => s && s.trim()).join("/"));
function sections(text: string) {
    const local = text.split(separator);
    console.log(local.length, local[1] === undefined, JSON.stringify(local));
    return text.split(/\n(?=##?\s)|(\n\n+)/g).filter(s => s && s.trim()).join("/");
}
console.log(sections(input));
console.log(JSON.stringify("xb".split(/(a)?b/, 2)));
console.log(JSON.stringify("ab".split(/(x)?$/)));
console.log(JSON.stringify("a1-b".split(/(\d)|(-)/)));
console.log(JSON.stringify("abc".split(/(b)?/)));
console.log(JSON.stringify("abc".split(/(a)|(b)/)));
console.log(JSON.stringify("abc".split(/((b))/)));
let mutable = /b/;
console.log(JSON.stringify("abc".split(mutable)));
mutable = /(a)|(b)/;
console.log(JSON.stringify("abc".split(mutable)));
console.log(JSON.stringify("abc".split(new RegExp("b"))));
console.log(JSON.stringify("abc".split("b", 1)));
function optional(text: string | null) {
    console.log(JSON.stringify(text?.split(/(a)?/)));
}
optional(null);
optional("abc");
const subject: string = "x";
console.log(JSON.stringify(subject.split?.(",")));
const obj: any = {};
try {
    obj?.method();
} catch (error) {
    console.log(error instanceof TypeError);
}
