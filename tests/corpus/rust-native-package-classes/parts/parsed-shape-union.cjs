function reply(kind) {
  if (kind === 0) return JSON.parse('{"ok":true,"value":"text"}');
  if (kind === 1) return JSON.parse('{"ok":false,"value":{"code":4}}');
  return JSON.parse('{"ok":false,"value":[1,2]}');
}
/** @returns {{ok: boolean, value: string} | {ok: boolean, value: {code: number}} | {ok: boolean, value: number[]}} */
function typed(kind) { return reply(kind); }
const a = typed(0), b = typed(1), c = typed(2);
console.log(a.ok, a.value.length, b.value.code, c.value[1]);
