import { SignJWT, jwtVerify } from 'jose';
import { nanoid } from 'nanoid';
import order from './order.cjs';

async function run() {
  if (process.argv[2] === '--ready') {
    console.log('ready');
    return;
  }
  const id = process.argv[2] || '42';
  // Public fixture data. No real credentials or clock-dependent claims.
  const key = new TextEncoder().encode('01234567890123456789012345678901');
  const token = await new SignJWT({ sub: id, jti: nanoid(12) })
    .setProtectedHeader({ alg: 'HS256' })
    .sign(key);
  const { payload } = await jwtVerify(token, key);
  const response = await order(payload.sub);
  console.log(response.status, response.data.receipt, payload.jti.length);
}

run();
