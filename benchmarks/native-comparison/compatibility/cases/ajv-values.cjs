const Ajv = require('ajv');
const ajv = new Ajv();
const valid = ajv.compile({type: 'number'});
console.log(valid(42), valid('42'), valid(false), valid(-0.5));
