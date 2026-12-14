// @rust-only
// @no-engine
const source = 'return function Item(p){\n  this.names=[]\n  this.labels={}\n  if(p)for(var ks=Object.keys(p),i=0;i<ks.length;++i)if(p[ks[i]]!=null&&ks[i]!=="__proto__")\n  this[ks[i]]=p[ks[i]]\n}';
function compile(body) {
  return Function(body)();
}
const Item = compile(source);
const other = new Function(source)();
const one = new Item({ title: "ok", keep: 0, active: false, missing: null });
const two = new Item();
one.names.push("item");
one.labels.kind = "local";
console.log(Item.name, Item.length, Item === other);
console.log(one.names.length, two.names.length, one.labels.kind, two.labels.kind);
console.log(one.title, one.keep, one.active, one.missing, Object.keys(one).join(","));
console.log(Item.prototype.constructor === Item, one instanceof Item, one instanceof other);

const schema = require("./schema.json");
function create(name) {
  const fields = schema[name].fields;
  let body = "return function " + name + "(p){\n  ";
  for (const key of Object.keys(fields)) {
    if (fields[key].keyType) body += "this." + key + "={}\n  ";
    else if (fields[key].rule === "repeated") body += "this." + key + "=[]\n  ";
  }
  return compile(body + 'if(p)for(var ks=Object.keys(p),i=0;i<ks.length;++i)if(p[ks[i]]!=null&&ks[i]!=="__proto__")\n  this[ks[i]]=p[ks[i]]\n}');
}
const Group = create("Group");
const group = new Group({ id: 42 });
console.log(Group.name, Object.keys(group).join(","), group.id, group.entries.length);
/** @param {Object.<string,*>} target
 * @param {Object.<string,*>} props
 * @returns {Object.<string,*>}
 */
function merge(target, props) {
  for (const key of Object.keys(props)) target[key] = props[key];
  return target;
}
console.log(merge(Group, { id: 19 }) === Group, Group.id, typeof Group);
if (process.argv[2]) compile(source + process.argv[2]);
