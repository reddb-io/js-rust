import { type Handler, isSelected, select } from "./predicates.ts";

function position(handlers: Handler[]): number {
  return handlers.findIndex(isSelected);
}

function first(value: number): number { return value; }
function second(value: number): number { return value + 1; }
select(second);
console.log(position([]), position([first]), position([first, second]));
const sparse = new Array<Handler>(3);
sparse[2] = second;
console.log(position(sparse), isSelected(first), isSelected(second));

function missing(value: number, index: number): boolean {
  console.log(index, value);
  return value === undefined;
}

function visit(values: number[]): void {
  console.log(values.findIndex(missing));
}
const values = new Array<number>(3);
values[0] = 42;
visit(values);

const dense: number[] = [1];
const predicate = (value: number) => value === 1;
console.log(dense.find(predicate));
