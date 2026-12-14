const helpers = module.exports;
/**
 * @param {Object.<string,*>} object
 * @returns {Array.<*>}
 */
helpers.keys = function keys(object) {
  if (object) {
    return Object.keys(object);
  }
  return [];
};
