// @rust-only
// @no-engine
interface Principal {
  type: string;
  id: string;
  roles?: readonly string[];
}
function key(principal: string | Principal) {
  return `user:${principal}`;
}
console.log(key("guest"), key({ type: "member", id: "1" }));

let calls = 0;
const label = {
  toString: () => {
    calls++;
    return "custom";
  },
  valueOf: () => 23,
};
console.log(`[${label}]`, calls);
console.log([label, label].join("/"), calls);
