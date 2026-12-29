const run = (fn) => { try { console.log(fn(5)); } catch (error) { console.log(error.message); } try { console.log(fn("ab").length); } catch (error) { console.log(error.message); } };
run(([...a]) => a);
run(([b, ...a]) => a);
function f([...a]) { return a.length; }
run(f);
