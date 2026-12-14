export const capture = Error.captureStackTrace ? Error.captureStackTrace : (...args) => {};
export const target = function (...args) { return this.tag; };
