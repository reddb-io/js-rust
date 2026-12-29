// @rust-only
// @no-engine
class Ordinary { get #value() { return 1; } }
try { throw new Ordinary(); } catch { console.log('caught'); }
