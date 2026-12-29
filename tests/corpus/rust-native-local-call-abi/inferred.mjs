// @rust-only
// @no-engine
import { makePlan, calls } from './lib/index.js';

function run(value) {
  let plan = makePlan({ value });
  console.log(plan.width);
}
run(1);
const plan = makePlan({ value: 2 });
console.log(plan.width);
function annotated(value) {
  /** @type {{width: number, fit: string, active: boolean, nested: {value: number}}} */
  const plan = makePlan({ value });
  console.log(plan.width);
}
annotated(3);
console.log(calls());

/** @param {{}} options */
function read(options = {}) { return options.width; }
/** @type {(options?: {}) => unknown} */
const arrow = (options = {}) => options.width;
console.log(read(), arrow());
