// @rust-only
// @no-engine
const metadata = Symbol("doc");
type Handler = (n: number) => number;
type Doc = { label: string };
type Documented = Handler & { [metadata]?: Doc };

function attach(handler: Handler, doc: Doc) {
  Object.defineProperty(handler, metadata, { value: doc });
}
function lookup(handler: Handler): Doc | undefined {
  return (handler as Documented)[metadata];
}

const add: Handler = n => n + 1;
const other: Handler = n => n + 2;
const info = { label: "start" };
const alias = add;
attach(add, info);
info.label = "changed";
console.log(alias(4), lookup(alias)?.label, lookup(other));
try {
  attach(alias, { label: "replacement" });
} catch (error) {
  console.log(error instanceof TypeError, lookup(add) === info);
}
