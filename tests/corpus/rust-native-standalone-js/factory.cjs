"use strict";
exports.Factory = void 0;
class Builder {
  static build(value) {
    return value + 1;
  }
  static label() {
    return "ready";
  }
}
exports.Factory = Builder;
