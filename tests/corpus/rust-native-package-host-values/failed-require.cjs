for (let attempt = 0; attempt < 2; attempt++) {
  try {
    require('./rf1-failed.cjs');
    console.log('loaded', attempt);
  } catch (error) {
    console.log('failed', attempt, error instanceof Error, String(error));
  }
}
