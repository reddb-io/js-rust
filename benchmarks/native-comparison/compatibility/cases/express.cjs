const express = require('express');
const app = express();
app.disable('x-powered-by');
app.get('/items/:id', function (req, res) { res.json({id: req.params.id}); });
console.log(app.disabled('x-powered-by'), app.get('env'), typeof app.listen);
