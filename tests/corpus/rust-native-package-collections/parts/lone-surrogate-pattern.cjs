var regex = "[\uD800-\uDBFF][\uDC00-\uDFFF]";
var astral = (options) => options && options.exact ? new RegExp(`^${regex}$`) : new RegExp(regex, "g");
console.log(astral({ exact: true }).test("😀"), astral({ exact: true }).test("a"), "a😀b🎉".match(astral()).length);
console.log(regex.length, JSON.stringify("\uD800"), "\uDC00x".charCodeAt(0).toString(16));
console.log("a😀b".replace(astral(), "  "));
const high = "\uD83D", low = "\uDE00";
console.log(high + low === "😀", (high + low).length, encodeURIComponent(high + low));
