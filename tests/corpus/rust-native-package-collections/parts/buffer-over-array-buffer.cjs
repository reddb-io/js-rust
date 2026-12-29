const buffer = new ArrayBuffer(8);
const shared = Buffer.from(buffer);
console.log(shared.length);
console.log(shared.write("hey", 1));
console.log(shared.toString("latin1", 1, 4));
console.log(shared[1]);
