'use strict';
// The install argument exercises computed writes of methods and their
// metadata on a freshly constructed subclass prototype.
class Client {
  close() {
    return 'closed';
  }
}
function makeClientConstructor(methods) {
  class ServiceClientImpl extends Client {}
  for (const name of Object.keys(methods)) {
    ServiceClientImpl.prototype[name] = methods[name];
    Object.assign(ServiceClientImpl.prototype[name], { path: '/' + name });
  }
  return ServiceClientImpl;
}
console.log(new Client().close());
if (process.argv[2] === 'install') {
  try {
    const Impl = makeClientConstructor({ ping: () => 'pong' });
    console.log(typeof Impl);
  } catch (error) {
    console.log(error.code, error.message);
  }
}
