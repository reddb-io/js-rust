import * as tls from 'node:tls';

const port = Number(process.env.JS_RUST_TLS_PORT);
const probe = process.argv[2] === 'unsupported';

function report(label: string, error: unknown) {
  console.log(label, (error as NodeJS.ErrnoException).code, (error as Error).message);
}

// The ordinary path connects without an explicit servername. The native-only
// probes must throw at the unsupported operation, even in a secure callback.
const socket = tls.connect({ host: '127.0.0.1', port, rejectUnauthorized: false }, () => {
  console.log('secure', socket.encrypted);
  if (probe) {
    try {
      const cert = socket.getPeerCertificate(true);
      console.log(cert.subject?.CN);
    } catch (error) { report('chain', error); }
    try {
      const cert = socket.getPeerCertificate();
      console.log(cert);
    } catch (error) { report('escape', error); }
    try {
      const cert = socket.getPeerCertificate();
      console.log(cert.subjectaltname);
    } catch (error) { report('field', error); }
    try {
      const cert = socket.getPeerCertificate();
      cert.valid_from = 'changed';
    } catch (error) { report('mutate', error); }
    try {
      const cert = socket.getPeerCertificate();
      console.log(cert.issuer?.CN);
    } catch (error) { report('unguarded', error); }
  }
  socket.destroy();
});
socket.on('error', (error: NodeJS.ErrnoException) => console.log('error', error.code));

if (probe) {
  try {
    const cert = socket.getPeerCertificate();
    console.log(cert.valid_from);
  } catch (error) { report('before', error); }
  try {
    const other = tls.connect({ host: '127.0.0.1', port, servername: 'localhost', ALPNProtocols: [] });
    other.destroy();
  } catch (error) { report('alpn', error); }
}
