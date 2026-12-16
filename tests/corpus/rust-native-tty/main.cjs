const tty = require("node:tty");
console.log(tty.isatty(0), tty.isatty(1), tty.isatty(2), tty.isatty(-1));
