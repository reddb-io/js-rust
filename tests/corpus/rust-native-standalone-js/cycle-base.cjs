module.exports = Base;
const derived = require("./cycle-derived.cjs");
function Base() {}
Base.prototype.marker = "ready";
Base.inherited = derived;
