module.exports = fetch;
function fetch(path) {
  return fetch.local(path);
}
fetch.local = path => "local " + path;
