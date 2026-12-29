const { retries = 9, base } = { retries: undefined, base: null };
class Job { constructor() { this.base = "x"; } }
console.log(retries, base, new Job().base);
