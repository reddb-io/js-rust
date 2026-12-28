function List() { this.length = 0; }
List.prototype = Object.create(Array.prototype);
List.prototype.constructor = List;
List.prototype.last = function () { return this[this.length - 1]; };
const list = new List();
list.push("a"); list.push("b", "c");
console.log(list.length, list.last(), list instanceof List, list instanceof Array, Array.isArray(list));
console.log(list.join("-"), list.indexOf("b"), Array.prototype.slice.call(list, 1).join());
console.log(list.map((x) => x + x).join(), "push" in list, Object.keys(list).join());
list.forEach((x, i) => console.log(i, x));
