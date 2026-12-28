// Text built, indexed, searched and matched piece by piece takes time in proportion to its length.
function build(piece, n) { let s = ""; for (let i = 0; i < n; i++) s += piece; return s; }
for (const [name, piece] of [["ascii", "ab c;"], ["wide", "é😀x;"]]) {
  const text = build(piece, 60000);
  console.log(name, text.length, text[text.length - 1], text.at(-2), text.charCodeAt(7), text.codePointAt(1));
  let h = 0; for (const c of text) h = (h * 31 + c.codePointAt(0)) | 0; console.log(h);
  h = 0; for (let i = 0; i < text.length; i++) h = (h * 33 + text.charCodeAt(i)) | 0; console.log(h);
  h = 0; for (let i = 0; i < text.length; i++) h = (h + text[i].length + text.charAt(i).length) | 0; console.log(h);
  let at = 0, count = 0; while ((at = text.indexOf(";", at)) >= 0) { count++; at++; } console.log(count);
  const re = /[^;]+|;/y; count = 0; while (re.lastIndex < text.length) { const m = re.exec(text); if (!m) break; count++; } console.log(count);
  const g = /;/g; count = 0; while (g.exec(text)) count++; console.log(count);
  let out = ""; for (let i = 0; i < text.length; i += 100) out += text.slice(i, i + 100).toUpperCase(); console.log(out.length, out === text.toUpperCase());
  let pre = ""; for (let i = 0; i < 20000; i++) pre = piece + pre; console.log(pre.length, pre === text.slice(0, pre.length), pre < text, pre + "!" > text);
  const table = {}; for (let i = 0; i < 2000; i++) table[text.slice(0, i % 300)] = i; console.log(Object.keys(table).length, table[text.slice(0, 250)]);
}
let html = ""; for (let i = 0; i < 100000; i++) html += `<li>${i}</li>`; console.log(html.length, html.split("<li>").length, html.replace(/<\/?li>/g, "").length, html.replaceAll("<li>", "$&-").length);
const halves = "x".repeat(300) + "\ud83d", rest = "\ude00" + "y".repeat(300); console.log((halves + rest).slice(299, 303), [...(halves + rest)].length, halves.isWellFormed(), (halves + rest).isWellFormed());
console.log("abcabc".lastIndexOf("abc", -5), "abcabc".lastIndexOf("abc", 2), "abc".lastIndexOf("", 9), "é".indexOf("", 9), "aéa".lastIndexOf("a"), "".split(""), "a,é,b".split(",", 2), "abc".split(""), "é😀".split(""));
console.log("a-b-c".replace("-", "[$`|$&|$'|$$]"), "é-b-c".replaceAll("-", "[$`|$&|$'|$$|$1]"), "aéb".replace(/é/, "<$`$&$'>"), "  é \n".trim().length, "  a ".trimStart() + "|", " a  ".trimEnd() + "|");
