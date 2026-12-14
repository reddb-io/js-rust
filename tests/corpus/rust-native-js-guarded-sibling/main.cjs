"use strict";
const kinds = require("./kinds.cjs");

class Builder {
  select(item) {
    const selected = item instanceof kinds.Label ? item : this.label(item);
    return selected.str;
  }

  keep(item) {
    const selected = item instanceof kinds.Label ? item : new kinds.Label("other");
    return selected === item;
  }

  label(item) {
    console.log("fallback", item.text);
    return new kinds.Label(item.text);
  }
}

const builder = new Builder();
console.log("converted", builder.select(new kinds.Fragment("output")));
console.log("identity", builder.keep(new kinds.Label("input")));
