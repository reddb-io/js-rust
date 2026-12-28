'use strict';
function describe(value) {
  const ctor = value.constructor;
  return [ctor.name, ctor('42')].join(':');
}
for (const value of [1, 'x', 3.5]) console.log(describe(value));
