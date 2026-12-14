const util = module.exports;
/**
 * @param {*} value
 * @returns {boolean}
 */
util.isObject = function isObject(value) {
  return value && typeof value === "object";
};
