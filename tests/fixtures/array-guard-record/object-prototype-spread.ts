const args: [object] = [{}];
const child = Object.create(...args);
console.log(Object.getPrototypeOf(child) === args[0]);
