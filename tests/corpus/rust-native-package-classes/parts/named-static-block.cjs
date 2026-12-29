var __defProp = Object.defineProperty;
var __name = (target, value) => __defProp(target, "name", { value, configurable: true });
var Command = class { static { __name(this, "Command"); } };
var List = class extends Command { static { __name(this, "ListCommand"); } };
console.log(Command.name, List.name);
var box = {}; box["List"] = List; box["Command"] = Command;
console.log(box["List"].name, box["Command"].name);
function make() { return class extends Command { x = 1; }; }
var Made = class extends make() { static { __name(this, "Made"); } };
console.log(Made.name);
box["Made"] = Made;
console.log(box["Made"].name);
