function h(v) {
  let first = 1;
  const later = () => { first = "changed"; };
  if (v) later();
  return typeof first === "string" ? first.toUpperCase() : first + 1;
}
console.log(h(0), h(1));
