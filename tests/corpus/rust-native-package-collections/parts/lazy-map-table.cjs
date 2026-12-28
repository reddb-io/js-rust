var load = () => {
  var ESCAPES = /* @__PURE__ */ new Map([["n", "\n"], ["r", "\r"], ["0", "\0"]]);
  function unescape2(c6) { return ESCAPES.get(c6) || c6; }
  var source = { list: [1, 2] };
  var schemas = new Map([["core", source.list], ["failsafe", ["a", 2]]]);
  function find(name) { return schemas.get(name); }
  return { unescape2, find };
};
var api = load();
console.log(JSON.stringify(api.unescape2("n")), api.unescape2("q"), JSON.stringify(api.find("core")), api.find("failsafe").length, api.find("none"));
