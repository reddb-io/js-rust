var __defProp = Object.defineProperty;
var __name = (target, value) => __defProp(target, "name", { value, configurable: true });
var List = class { static { __name(this, "ListCommand"); } };
console.log(List.name);
var Other = class extends List { static { __defProp(this, "name", { value: "Direct", configurable: true }); } };
console.log(Other.name);
