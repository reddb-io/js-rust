// A library that captures the standard built-ins from a context object, as
// lodash's runInContext does.
var keys = Object.keys;
function make(C, message) {
  return new C(message);
}
function run(context) {
  context = context == null ? globalThis : context;
  var Array = context.Array, Function = context.Function, Object = context.Object, String = context.String;
  var Error = context.Error, TypeError = context.TypeError, RegExp = context.RegExp, Math = context.Math, Date = context.Date;
  var arrayProto = Array.prototype, funcProto = Function.prototype, objectProto = Object.prototype;
  var funcToString = funcProto.toString;
  var hasOwnProperty = objectProto.hasOwnProperty;
  var nativeObjectToString = objectProto.toString;
  console.log(funcToString.call(Object));
  console.log(funcToString.call(hasOwnProperty));
  console.log(funcToString.call(Math.max));
  console.log(nativeObjectToString.call([]), hasOwnProperty.call({ a: 1 }, "a"));
  console.log(arrayProto.join.call([1, 2], "-"), arrayProto.reverse.call([1, 2]).join(), typeof arrayProto.push, typeof arrayProto.splice);
  var sort = arrayProto.sort;
  console.log(sort.call([3, 1, 10, 2]).join(), sort.call([3, 1, 2], function (a, b) { return b - a; }).join(), sort.call([undefined, "b", , "a"]).length);
  console.log(typeof String.prototype.replace, typeof String.prototype.split, typeof Error.prototype, TypeError.name);
  console.log(context.parseInt("42"), context.isFinite(1), Math.ceil(1.2), typeof Date.now());
  var Symbol = context.Symbol;
  console.log(typeof Symbol.iterator, typeof Symbol.toStringTag, typeof Symbol.prototype.toString);
  console.log(RegExp("^a").test("ab"), new TypeError("boom").message, new Error("x") instanceof Error);
  console.log(Object.getPrototypeOf({}) === objectProto, typeof Object.create(null), Object.getOwnPropertySymbols({}).length);
  console.log(context.Object.keys === keys, context.globalThis === context, context.Date.now === Date.now);
  console.log(keys.call(null, { one: 1, two: 2 }).join(), Object.entries({ three: 3 }).join());

  var list = [context.Error, context.TypeError, context.RangeError];
  for (var i = 0; i < list.length; i++) {
    var error = make(list[i], "boom " + i);
    console.log(error.message, error.name, keys(error).length, error instanceof Error, context.String(error));
  }
  var proto = context.TypeError.prototype;
  console.log(JSON.stringify([proto.message, proto.name, make(context.TypeError).message]));
  console.log(JSON.stringify(make(context.Error).message), context.String(make(context.Error)));
}
run();
