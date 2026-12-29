if (require.main === module) console.log("main");
else console.log("not main");
console.log(require.main !== module, module === require.main, typeof require.main, !require.main, !module.parent);
