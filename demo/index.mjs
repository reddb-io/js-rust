import { performance } from 'node:perf_hooks';
import { SignJWT, jwtVerify } from 'jose';
import { nanoid } from 'nanoid';
import order from './order.cjs';

async function run() {
  if (process.argv[2] === '--ready') {
    console.log('ready');
    return;
  }
  const batch = process.argv[2] === '--batch';
  const count = batch ? Number(process.argv[3]) : 1;
  if (!(count >= 1 && count <= 10000 && count === Math.floor(count))) {
    throw new Error('Expected 1 to 10000 orders');
  }
  const receipts = [];
  const warmup = batch ? 20 : 0;
  let start = 0;
  let authMs = 0;
  let ordersMs = 0;
  for (let i = -warmup; i < count; ++i) {
    if (batch && i === 0) {
      console.log('warm');
      start = performance.now();
    }
    const id = batch ? String(100 + i) : process.argv[2] || '42';
    const before = batch ? performance.now() : 0;
    // Public fixture data. No real credentials or clock-dependent claims.
    const key = new TextEncoder().encode('01234567890123456789012345678901');
    const token = await new SignJWT({ sub: id, jti: nanoid(12) })
      .setProtectedHeader({ alg: 'HS256' })
      .sign(key);
    const { payload } = await jwtVerify(token, key);
    const signed = batch ? performance.now() : 0;
    const response = await order(payload.sub);
    if (!batch) {
      console.log(response.status, response.data.receipt, payload.jti.length);
      return;
    }
    if (i >= 0) {
      authMs += signed - before;
      ordersMs += performance.now() - signed;
      receipts.push(response.status + ' ' + response.data.receipt + ' ' + payload.jti.length);
    }
  }
  console.log('batch', performance.now() - start, authMs, ordersMs);
  console.log(receipts.join('\n'));
}

run();
