var __defProp = Object.defineProperty;
var __name = (target, value) => __defProp(target, "name", { value, configurable: true });
var load = () => {
  var Indexed = class { constructor(name = "x") { this.name = name; } getItem(key) { return this.name + key; } };
  var InMemoryStorage = class {
    static { __name(this, "InMemoryStorage"); }
    store;
    constructor(store = {}) { this.store = store; }
    getItem(key) { if (key in this.store) { return this.store[key]; } return null; }
    setItem(key, value2) { this.store[key] = value2; }
  };
  var inMemoryStorage = new InMemoryStorage();
  function localStorage2() {
    if (typeof self === "object" && self.indexedDB) { return new Indexed(); }
    if (typeof window === "object" && window.localStorage) { return window.localStorage; }
    return inMemoryStorage;
  }
  __name(localStorage2, "localStorage");
  function use({ cache: cache6 = localStorage2(), id }) {
    cache6.setItem("k", id);
    return cache6.getItem("k");
  }
  return { use, name: localStorage2.name };
};
var api = load();
console.log(api.use({ id: 4 }), api.name);
