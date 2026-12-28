module.exports = class _X { static E = "x"; m() { return [1].map(() => _X.E); } };
exports.Y = module.exports;
var Z = class _Z { static E = "z"; m() { return [1].map(() => _Z.E); } n() { return [1].map(() => new _Z() instanceof _Z); } };
console.log(new module.exports().m()[0], new Z().m()[0], new Z().n()[0]);
