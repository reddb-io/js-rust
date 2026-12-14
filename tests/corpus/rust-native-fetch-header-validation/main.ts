// @rust-only
// @no-engine
const headers = new Headers({ "X-Mode": " \t value\r\n" })
headers.append("x-mode", "\t next  ")
console.log(headers.get("x-MODE"))
headers.set("x-mode", "\t\u00a0ok\u00a0 ")
try { headers.set("X-mode", "bad\nvalue") } catch (e) { console.log(e instanceof TypeError) }
try { headers.append("X-mode", "bad\0value") } catch (e) { console.log(e instanceof TypeError) }
try { headers.append("X-mode", "€") } catch (e) { console.log(e instanceof TypeError) }
console.log(JSON.stringify(headers.get("x-mode")))
try { new Headers({ "bad key": "1" }) } catch (e) { console.log(e instanceof TypeError) }
try { headers.get("") } catch (e) { console.log(e instanceof TypeError) }
try { headers.has("a:b") } catch (e) { console.log(e instanceof TypeError) }
try { headers.delete("a b") } catch (e) { console.log(e instanceof TypeError) }
for (const status of [204, 205, 304]) {
  try { new Response("", { status }) } catch (e) { console.log(status, e instanceof TypeError) }
  console.log(new Response(null, { status }).status)
}
console.log(new Response("ok", { headers: { test: "  yes " } }).headers.get("test"))
