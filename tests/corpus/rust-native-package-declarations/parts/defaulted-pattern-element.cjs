const parse = () => { return [{ d: [] }, [1], undefined]; };
let [p, q, r] = parse();
r = r || 7;
console.log(q.length, r);
