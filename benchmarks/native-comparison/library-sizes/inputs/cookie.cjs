const cookie=require('cookie'); const c=cookie.parse('lang=pt; mode=full'); console.log(c.lang,c.mode);console.log(cookie.serialize("topic","rust js"));
