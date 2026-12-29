const length = 3;
console.log(Array.from({ length }).length, JSON.stringify(Array.from({ length }).fill(2)));
console.log(JSON.stringify(Array.from({ length: 4 }, (_, i) => i * i)));
console.log(JSON.stringify(Array.from({ length: 2 }).map((_, index) => ({ index }))));
console.log(JSON.stringify([1, ...Array.from({ length: length - 1 }, () => "x")]));
const grid = Array.from({ length: 2 }, () => Array.from({ length: 2 }, () => false));
grid[1][0] = true;
console.log(JSON.stringify(grid));
console.log(JSON.stringify(Array.from({ length: 2, 0: "a", 1: "b" })));
console.log(JSON.stringify(Array.from({ length: -1 })), JSON.stringify(Array.from({ length: "2" }, (v, i) => [v === undefined, i])), JSON.stringify(Array.from({})));
const spread = Array.from({ length: 2 });
function dist(sum, length) {
  const result = Array.from({ length }).fill(Math.floor(sum / length));
  return result.map((element, index) => element + (index < sum % length ? 1 : 0));
}
console.log(JSON.stringify(dist(10, 4)));
