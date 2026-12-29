class Unsupported extends Error { constructor(name) { super("unsupported " + name); this.name = "Unsupported"; } }
const asyncGlobalReplace = async (text, regex, fn) => {
  const jobs = []; text.replace(regex, (_, key) => { jobs.push(fn(key)); return ""; });
  const values = await Promise.all(jobs); return text.replace(regex, () => values.shift());
};
class Evaluate {
  constructor(refs) { this.refs = refs; }
  async evaluate(expression) {
    const self = this;
    class Intrinsics {
      evaluateIntrinsic(intrinsic) {
        const fn = this[intrinsic.name];
        if (!fn) throw new Unsupported(intrinsic.name);
        const args = Array.isArray(intrinsic.args) ? intrinsic.args : [intrinsic.args];
        return fn.apply(this, args);
      }
      async "Fn::Join"(separator, args) { const values = await self.evaluate(args); return values.join(separator); }
      async "Fn::Split"(separator, args) { const text = await self.evaluate(args); return text.split(separator); }
      async Ref(id) { const target = self.refs[id]; if (target !== undefined) return target; throw new Error("no ref " + id); }
      async "Fn::GetAtt"(id, name) { return id + "/" + name; }
      async "Fn::Sub"(template) {
        return asyncGlobalReplace(template, /\${([^}]*)}/g, (key) => {
          const parts = key.split("."); return parts.length === 1 ? this.Ref(key) : this["Fn::GetAtt"](parts[0], parts.slice(1).join("."));
        });
      }
    }
    if (expression == null) return expression;
    if (Array.isArray(expression)) return Promise.all(expression.map((item) => this.evaluate(item)));
    const intrinsic = this.parse(expression);
    if (intrinsic) return new Intrinsics().evaluateIntrinsic(intrinsic);
    return expression;
  }
  parse(x) { if (typeof x !== "object") return undefined; const keys = Object.keys(x); return keys.length === 1 && (keys[0].startsWith("Fn::") || keys[0] === "Ref") ? { name: keys[0], args: x[keys[0]] } : undefined; }
}
class Odd { "a:b"() { return 1; } "x.y"() { return 2; } "with space"() { return 3; } get "p:q"() { return 4; } "1"() { return 5; } }
async function main() {
  const e = new Evaluate({ A: "a", B: "b" });
  console.log(await e.evaluate({ "Fn::Join": ["-", [{ Ref: "A" }, { Ref: "B" }, "c"]] }));
  console.log((await e.evaluate({ "Fn::Split": [",", "1,2"] })).length, await e.evaluate({ "Fn::Sub": "x ${A} ${B.c.d} y" }));
  try { await e.evaluate({ "Fn::Nope": [] }); } catch (error) { console.log(error.name, error.message); }
  try { await e.evaluate({ Ref: "Z" }); } catch (error) { console.log(error.message); }
  const odd = new Odd(); console.log(odd["a:b"](), odd["x.y"](), odd["with space"](), odd["p:q"], odd["1"](), odd[1](), Object.getOwnPropertyNames(odd).length);
}
main();
