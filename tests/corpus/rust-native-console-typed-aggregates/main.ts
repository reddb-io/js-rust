// Recker's timing connector logs `console.log('[TIMING] Stored for x:', timings)`
// when DEBUG_TIMING is set. Exercise both primitive and object formatting.
interface ConnectionTimings {
  dns: number;
  tcp: number;
  tls: number;
  total: number;
}
const timings: ConnectionTimings = { dns: 1.5, tcp: 2, tls: 0, total: 3.5 };
console.log('[TIMING] total for example.com:', timings.total, timings.dns > 1);
if (process.argv[2] === 'debug') {
  try {
    console.log('[TIMING] Stored for example.com:', timings);
  } catch (error) {
    console.log('debug', (error as { code?: string }).code, (error as Error).message);
  }
}
