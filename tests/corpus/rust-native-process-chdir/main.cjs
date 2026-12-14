const original = process.cwd();
function change(options) {
  if (options.cwd != null && process.chdir !== undefined && !process.chdir.disabled) {
    process.chdir(options.cwd);
  }
}
try {
  change({ cwd: ".." });
  console.log("changed", process.cwd() !== original);
} finally {
  process.chdir(original);
}
console.log("restored", process.cwd() === original);
try {
  process.chdir("js-rust-missing-directory-83e25");
} catch (error) {
  console.log(error.name, error.code, error.message.includes(original), error.message.includes("js-rust-missing-directory-83e25"));
}
console.log("unchanged", process.cwd() === original);
