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

const contentType = require('content-type');
const debug = require('debug');
const { parse } = require('dotenv');
const encodeUrl = require('encodeurl');
const escapePattern = require('escape-string-regexp');
const fresh = require('fresh');
const isNumber = require('is-number');
const kleur = require('kleur');
const media = require('media-typer');
const parseUrl = require('parseurl');
const range = require('range-parser');
const status = require('statuses');
const typeIs = require('type-is');
const vary = require('vary');

const options = parse('LANGUAGE=pt-BR');
const log = debug('orders');
kleur.enabled = false;

// Produce HTTP metadata from the same request and serialized payload.
function describe(req, size, type) {
  const parsed = contentType.parse(type + '; charset=utf-8');
  const file = encodeUrl('receipt ' + req.params.id + '.json');
  const slice = range(size, 'bytes=0-99');
  const etag = '"' + req.params.id + '"';
  return [
    parseUrl(req).pathname, file, escapePattern('receipt.json'),
    parsed.parameters.charset, media.parse(parsed.type).subtype,
    typeIs.is(parsed.type, ['json']), vary.append('Accept', 'Cookie'),
    slice[0].end, fresh({ 'if-none-match': etag }, { etag }),
    isNumber(req.params.id), kleur.green(status(200)), log.namespace
  ].join('|');
}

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
  const type = mime.lookup('receipt.json');
  const receipt = [
    id, lang, escape(req.query.label), total, dayjs(due).format('YYYY-MM-DD'),
    ms('1h'), type, bytes(wire.length), same, describe(req, wire.length, type)
  ].join('|');
  res.finishOrder(JSON.stringify({ receipt }));
});

// Exercise the full request/response chain without a port or external service.
function dispatch(config) {
  return new Promise(function (resolve, reject) {
    const req = {
      method: 'GET',
      url: config.url + '?' + qs.stringify(config.params),
      headers: { cookie: cookie.serialize('lang', options.LANGUAGE) }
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
