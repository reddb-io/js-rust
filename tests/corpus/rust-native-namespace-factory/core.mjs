export const create = (tag) => (item) => tag + item;
export const parse = create("value:");
export const target = function (item) { return this.tag + item; };
