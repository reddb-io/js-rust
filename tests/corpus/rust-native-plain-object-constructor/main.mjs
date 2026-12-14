function inspect(value) {
  const ctor = value.constructor;
  if (ctor === undefined) return "missing";
  if (typeof ctor !== "function") return "shadowed";
  const proto = ctor.prototype;
  return [ctor.name, ctor.length, Object.prototype.hasOwnProperty.call(proto, "isPrototypeOf"),
    proto.isPrototypeOf(value), ctor === proto.constructor].join("/");
}
console.log(inspect({ tag: true }));
console.log(inspect({ constructor: "own" }));
console.log(inspect({ constructor: undefined }));
console.log(inspect(Object.create(null)));
