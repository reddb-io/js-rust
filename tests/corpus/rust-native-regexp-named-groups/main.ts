function read(text: string): string {
  const match = /^(?<id>[a-z]+)(?:\.(?<tld>[a-z]+))?$/.exec(text);
  if (!match?.groups) return "no match";
  const { id: username, tld } = match.groups;
  return username + ":" + (tld ?? "none");
}
console.log(read("alpha.net"), read("bravo"), read("123"));

const row = "a".match(/(?<first>a)(?<second>b)?/);
if (row !== null && row.groups) {
  console.log(row.groups.first, row.groups.second, Object.keys(row.groups).join(","));
  console.log(row.groups === row.groups, Object.getPrototypeOf(row.groups) === null);
  row.groups.first = "changed";
  console.log(row.groups.first, row[1]);
}

const other = /(?<first>c)/.exec("c");
if (other !== null) {
  other[1] = "slot";
  console.log(other.groups?.first, other[1]);
}
const plain = /a/.exec("a");
console.log(plain?.groups, "a".match(/(?<x>a)/g)?.groups);
