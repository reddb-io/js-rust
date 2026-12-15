import { twice } from "./numbers.mjs";
export { twice } from "./numbers.mjs";

export function total(items) {
  const price = twice(items);
  return price + 2;
}

export const discount = (price) => price >= 50 ? price - 5 : price;
