let n = 0; const a = () => { n++; }, b = () => null;
void 0; undefined; null; void a(); n ? a() : void 0; n > 5 ? b() : a(); (a(), undefined);
n && a(); console.log(n);
