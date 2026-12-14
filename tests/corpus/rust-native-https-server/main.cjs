'use strict'
const https = require('node:https')
const fs = require('node:fs')
const path = require('node:path')
const certs = path.join(__dirname, '../../fixtures/server/certs')
const cert = fs.readFileSync(path.join(certs, 'localhost.pem'))
const key = fs.readFileSync(path.join(certs, 'localhost-key.pem'))
const ca = fs.readFileSync(path.join(certs, 'ca.pem'), 'utf8')
const server = https.createServer({ key, cert, ca }, (req, res) => {
  res.writeHead(200, { connection: 'close' })
  res.end('hello ' + req.url)
})
server.listen(0, '127.0.0.1', () => {
  const { port } = server.address()
  const request = https.request({ hostname: '127.0.0.1', port, ca, path: '/tls' }, res => {
    let body = ''
    res.on('data', chunk => { body += chunk.toString() })
    res.on('end', () => {
      console.log(res.statusCode, body)
      server.close(() => console.log('closed'))
    })
  })
  request.on('error', error => {
    console.log('request failed', error.message)
    server.close()
  })
  request.end()
})
