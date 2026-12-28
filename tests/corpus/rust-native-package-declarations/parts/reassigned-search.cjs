function find(list, name) {
  let found = list[0];
  found = list.find((item) => item.name === name);
  return found;
}
console.log(find([{ name: "a" }], "a"), find([{ name: "a" }], "b"));
