import { SignJWT, jwtVerify } from 'jose';
import order from './order.cjs';

async function run() {
  const id = process.argv[2] || '42';
  // Public fixture data. No real credentials or clock-dependent claims.
  const key = new TextEncoder().encode('01234567890123456789012345678901');
  const token = await new SignJWT({ sub: id })
    .setProtectedHeader({ alg: 'HS256' })
    .sign(key);
  const { payload } = await jwtVerify(token, key);
  const response = await order(payload.sub);
  console.log(response.status, response.data.receipt);
}

run();
