function encode(fields: Record<string, string>): string {
  return new URLSearchParams(fields).toString();
}

const fields = "title,owner";
const params = new URLSearchParams({ fields, token: "a + b&c=7?", empty: "" });
console.log(params.toString(), params.get("token"), params.has("empty"));
params.append("fields", "again");
console.log(params.toString());
console.log(encode({ x: "a b", y: "100%", city: "São Paulo", emoji: "💫" }));
console.log(encode({}));
const input = { "10": "a", "2": "b", "a&b": "x+y", "": "empty key" };
const saved = new URLSearchParams(input);
input["10"] = "changed";
console.log(saved.toString(), encode(input));
console.log(new URLSearchParams({ token: "a", sig: "=", allow_source: "true" }).toString());
console.log(new URLSearchParams("?x=1&x=b+c").toString(), new URLSearchParams().toString());
