const axios = require('axios');
const client = axios.create({
  baseURL: 'https://example.test/v1',
  adapter: function (config) {
    return Promise.resolve({status: 200, statusText: 'OK', data: '{"ok":true}', headers: {}, config});
  }
});
client.interceptors.request.use(function (config) {
  config.params = {q: 'red db'};
  return config;
});
client.get('/items').then(function (response) {
  console.log(response.status, response.data.ok, client.getUri(response.config));
}).catch(function (error) {
  console.log('error', error.message);
});
