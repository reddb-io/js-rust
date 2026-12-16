const axios = require('axios');
const express = require('express');
const qs = require('qs');
const cookie = require('cookie');
const yaml = require('yaml');
const dayjs = require('dayjs');
const { addDays } = require('date-fns/addDays');
const sum = require('lodash/sum');
const bytes = require('bytes');
const ms = require('ms');
const mime = require('mime-types');
const escape = require('escape-html');
const equal = require('fast-deep-equal');
const protobuf = require('protobufjs');

const app = express();
app.disable('x-powered-by');
const settings = yaml.parse('days: 1\nfee: 8\n');
app.get('/orders/:id', function (req, res) {
  const id = req.params.id;
  const lang = cookie.parse(req.headers.cookie).lang;
  const total = sum([Number(id), settings.fee]);
  const due = addDays(new Date(2024, 1, 28), settings.days);
  const writer = protobuf.Writer.create();
  writer.uint32(8).uint32(total);
  const wire = writer.finish();
  const reader = protobuf.Reader.create(wire);
  const same = equal([reader.uint32(), reader.uint32()], [8, total]);
  const receipt = [
    id, lang, escape(req.query.label), total, dayjs(due).format('YYYY-MM-DD'),
    ms('1h'), mime.lookup('receipt.json'), bytes(wire.length), same
  ].join('|');
  res.finishOrder(JSON.stringify({ receipt }));
});

// Exercise the full request/response chain without a port or external service.
function dispatch(config) {
  return new Promise(function (resolve, reject) {
    const req = {
      method: 'GET',
      url: config.url + '?' + qs.stringify(config.params),
      headers: { cookie: cookie.serialize('lang', 'pt-BR') }
    };
    const res = {
      finishOrder: function (data) {
        resolve({ status: 200, statusText: 'OK', data, headers: {}, config });
      }
    };
    app.handle(req, res, function (error) {
      reject(error || new Error('Order route did not match'));
    });
  });
}

const client = axios.create({ adapter: dispatch });
client.interceptors.request.use(function (config) {
  config.params = { label: '<red db>' };
  return config;
});

module.exports = function order(id) {
  return client.get('/orders/' + id);
};
