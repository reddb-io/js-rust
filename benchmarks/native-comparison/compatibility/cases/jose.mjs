import { SignJWT, jwtVerify } from 'jose';

async function run() {
  const key = new TextEncoder().encode('01234567890123456789012345678901');
  const token = await new SignJWT({ sub: 'fixture' })
    .setProtectedHeader({ alg: 'HS256' })
    .sign(key);
  const { payload } = await jwtVerify(token, key);
  console.log(payload.sub, token);

  const parts = token.split('.');
  const bad = parts[0] + '.' + parts[1] + '.' + (parts[2][0] === 'A' ? 'B' : 'A') + parts[2].slice(1);
  try {
    await jwtVerify(bad, key);
    console.log('invalid token accepted');
  } catch (error) {
    console.log(error.code);
  }
}
run();
