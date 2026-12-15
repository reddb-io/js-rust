const axios = require('axios');
const client = axios.create({baseURL: 'https://example.test/api/'});
console.log(client.getUri({url: 'items', params: {q: 'red db', page: 2}}));
console.log(axios.isAxiosError(new Error('ordinary')), axios.VERSION);
