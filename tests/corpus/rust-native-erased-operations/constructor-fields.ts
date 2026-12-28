const constructors = { RegExp, Object, Symbol, Function };
console.log(constructors.RegExp === RegExp, constructors.Object === Object);
console.log(constructors.Symbol === Symbol, constructors.Function === Function);
for (const [key, value] of Object.entries(constructors)) {
  console.log(key, typeof value, value.name);
}
