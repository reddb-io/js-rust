class Collector {
  constructor() {
    this.total = 0;
  }
  push(chunk) {
    this.total += chunk.length;
  }
}

const buffers = ["", new Collector()];
function merge(mode, chunk) {
  switch (mode) {
    case 0:
      buffers[0] += chunk;
      return buffers[0].length;
    default:
      buffers[mode].push(chunk);
      return buffers[mode].total;
  }
}

console.log(merge(0, "ab"), merge(0, "cde"), merge(1, "xyz"), merge(1, "q"));
console.log(`${buffers[0]}`, buffers[1].total);
const mixed = [1, "a"];
mixed[0] += 2;
mixed[1] += 3;
console.log(mixed[0], mixed[1], typeof mixed[0], typeof mixed[1]);
