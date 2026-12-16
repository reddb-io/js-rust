const semver = require('semver');
console.log(semver.valid('v1.2.3'), semver.satisfies('1.2.3', '^1.0.0'));
console.log(semver.inc('1.2.3', 'minor'), semver.gt('1.3.0', '1.2.3'));
