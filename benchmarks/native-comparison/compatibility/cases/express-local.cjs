const express = require('express');
const app = express();
app.disable('x-powered-by');
app.get('/items/:id', function (req, res) {
  console.log(req.method, req.params.id, req.query.q, req.app === app);
});
app.handle({method: 'GET', url: '/items/42?q=test', headers: {}}, {}, function (err) {
  console.log(err ? err.message : 'unmatched');
});
