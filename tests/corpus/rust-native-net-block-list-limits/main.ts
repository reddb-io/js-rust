// @rust-only
// @no-engine
import { BlockList } from 'node:net'
const b = new BlockList()
b.addSubnet('192.0.2.1', 32)
b.addSubnet('::2', 128, 'ipv6')
console.log(b.check('192.0.2.1'), b.check('192.0.2.2'), b.check('::2', 'ipv6'), b.check('::3', 'ipv6'))
try { b.addAddress('abc') } catch (e: any) { console.log(e.name, e.code) }
try { b.addSubnet('1.2.3.4', 33) } catch (e: any) { console.log(e.name, e.code) }
try { b.addRange('1.2.3.4', '1.2.3.3') } catch (e: any) { console.log(e.name, e.code) }
console.log(b.rules.length)
b.addSubnet('1.2.3.4', 0)
console.log(b.check('0.0.0.0'), b.check('255.255.255.255'), b.check('::1', 'ipv6'))
