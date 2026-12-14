// @rust-only
// @no-engine
import * as net from 'node:net'
const rules = new net.BlockList()
rules.addSubnet('2001:db8:1234::5', 48, 'ipv6')
rules.addAddress('::ffff:192.0.2.5', 'ipv6')
rules.addRange('::1', '::3', 'ipv6')
rules.addSubnet('10.0.0.1', 8)
for (const host of ['2001:db8:1234:1::', '2001:db8:1235::', '::', '::1', '::2', '::3', '::4', '::ffff:10.2.3.4', '10.0.0.1']) {
  console.log(host, rules.check(host, 'ipv6'))
}
console.log(rules.check('192.0.2.5'), rules.check('::1'), rules.rules.join('|'))
