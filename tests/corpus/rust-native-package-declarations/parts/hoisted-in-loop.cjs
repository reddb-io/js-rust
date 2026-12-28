function last(list) {
  for (var i = 0; i < list.length; i++) var item = list[i];
  return item;
}
console.log(last(["a", "b"]), last([]));
