const buffered = Buffer.concat([Buffer.from("ab\r\n"), Buffer.from("cd")], 6);
console.log(buffered.indexOf("\r\n"), buffered.length, buffered.indexOf("cd", 1), buffered.indexOf(99), buffered.indexOf(Buffer.from("d")), buffered.indexOf(""), buffered.lastIndexOf("b"), buffered.includes("cd"), buffered.indexOf("zz"), buffered.indexOf("6364", 0, "hex"));
