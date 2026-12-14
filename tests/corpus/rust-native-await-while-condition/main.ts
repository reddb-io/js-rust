async function drain() {
  let cursor = 0;
  async function take() {
    console.log("take", cursor);
    return cursor < 3 ? ++cursor : 0;
  }
  let item;
  while ((item = await take())) {
    if (item === 2) continue;
    console.log("send", await Promise.resolve(item));
  }
  console.log("end", item, cursor);
  let next = true;
  while (await Promise.resolve(next)) {
    console.log("once");
    next = false;
  }
}
drain();
