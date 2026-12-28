// @rust-only
// @no-engine
const fs = require("node:fs");

function positive(date) {
  return date instanceof Date && date.getTime() > 0;
}
fs.stat(__filename, function (error, stats) {
  if (error) throw error;
  const first = stats.mtime;
  console.log("callback", positive(first), stats.mtime === first, stats.atime === stats.atime);
});
