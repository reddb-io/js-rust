var newline = "\n";
function generate(body, keep) {
  var range, content, result = ["{", newline], that = this;
  (function () {
    if (body.length === 0 && keep) {
      range = [0, 5];
      if (range[1] - range[0] > 2) {
        content = "\nabc".substring(0, 4);
        if (content[0] === "\n") result = ["{"];
        result.push(content);
      }
    }
    var i, fragment;
    for (i = 0; i < body.length; ++i) {
      fragment = nested(body[i]);
      if (Array.isArray(fragment)) result.push(fragment);
      else result.push([fragment, newline]);
    }
  })();
  result.push("}");
  return flatten(result);
}
function nested(value) { return typeof value === "string" ? value : value.map((v) => [v, ";"]); }
function flatten(arr) {
  var i, elem, result = "";
  for (i = 0; i < arr.length; ++i) { elem = arr[i]; result += Array.isArray(elem) ? flatten(elem) : elem; }
  return result;
}
console.log(JSON.stringify(generate([], true)), JSON.stringify(generate(["a", ["b", "c"]], false)));
