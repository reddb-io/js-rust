// @rust-only
// @no-engine
import { BlockList } from 'node:net'

const rules = new BlockList()
const alias = rules
rules.addAddress('10.0.0.1')
alias.addSubnet('192.168.1.2', 24)
rules.addRange('172.16.0.2', '172.16.0.5')
for (const host of ['10.0.0.1', '10.0.0.2', '192.168.1.255', '192.168.2.0', '172.16.0.1', '172.16.0.2', '172.16.0.5', '172.16.0.6', 'invalid']) {
  console.log(host, alias.check(host))
}
console.log(rules === alias, rules === new BlockList(), Object.keys(rules).length)
console.log(rules.rules.join('|'))
