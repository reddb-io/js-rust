// @rust-only
// @no-engine
class Fault extends Error {}
var Constructor: typeof Fault | undefined;
function make(): void { new Constructor!(); }
try { make(); } catch (error) { console.log(error instanceof TypeError); }
