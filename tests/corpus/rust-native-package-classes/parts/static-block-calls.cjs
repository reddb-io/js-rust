var note = (target, value) => { console.log("block", value); };
var List = class { static { note(this, "ListCommand"); } };
var Other = class extends List { static { note(this, "Other"); console.log("two"); } };
class Decl { static { note(this, "Decl"); } }
console.log(typeof List, typeof Other, typeof Decl);
