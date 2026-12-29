const thenable = (v) => { const o = {}; o.then = (resolve) => resolve(v); return o; };
Promise.resolve(1).then(() => thenable("five")).then((v) => console.log(typeof v, v));
