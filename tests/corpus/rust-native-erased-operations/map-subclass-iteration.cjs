class B7 extends Map {}
const t = (name, make) => { try { console.log(name, make()); } catch (error) { console.log(name, error.name, error.message); } };
t("a", () => [...new B7([["a", 1]]).keys()].join());
t("b", () => { const m = new B7([["a", 1]]); return [...m.keys()].join(); });
t("c", () => { const m = new B7([["a", 1]]); return Array.from(m.values()).join(); });
t("d", () => { const m = new B7([["a", 1]]); return [...m].join(); });
t("e", () => { const m = new B7([["a", 1]]); return [...m.entries()].join(); });
t("f", () => { const m = new B7([["a", 1]]); let out = ""; for (const [k, v] of m) out += k + v; for (const k of m.keys()) out += k; m.forEach((v, k) => { out += v + k; }); return out; });
