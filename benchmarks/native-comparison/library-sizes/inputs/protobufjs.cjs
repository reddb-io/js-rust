const pb = require('protobufjs');
const result = pb.parse('syntax = "proto3"; message Item { string title = 1; uint32 total = 2; }');
const schema = result.root.lookupType("Item");
console.log(schema.name, schema.fields.title.id, schema.fields.total.type);
const writer = pb.Writer.create();
writer.uint32(8).uint32(150).uint32(16).bool(true);
const bytes = writer.finish();
const reader = pb.Reader.create(bytes);
console.log(reader.uint32(), reader.uint32(), reader.uint32(), reader.bool());
