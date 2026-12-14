"use strict";

class Token {}
class Label extends Token {
  constructor(str) { super(); this.str = str; }
}
class Fragment extends Token {
  constructor(text) { super(); this.text = text; }
}
exports.Label = Label;
exports.Fragment = Fragment;
