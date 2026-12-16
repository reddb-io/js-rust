# Native JavaScript runtime checks

The package cases use the original [entry programs](cases/) and [matrix runner](run.mjs). Rows 22 and 23 exercise local requests separately. The compiler tests use independent [JavaScript fixtures](../../../packages/compiler-rust/tests/native/dynamic_builtins.rs) with Node as the reference. Rows 37 and 38 compare the [profile controls](results-profile-checks.json). The remaining compiler tests use separate [function profile fixtures](../../../packages/compiler-rust/tests/native/function_profiles.rs). A pass applies to the listed behavior only.

| # | Input | Checked behavior | Outcome |
| ---: | --- | --- | --- |
| 1 | axios | URL composition, query escaping, version and ordinary error classification | pass |
| 2 | express | Create an application, change a setting and register a parameterized route | pass |
| 3 | qs | Serialize a numeric value | pass |
| 4 | dayjs | Leap day formatting, days in month and day difference | pass |
| 5 | date-fns | Add a day to February 28 in a leap year | pass |
| 6 | jose | Sign, verify and reject a modified signature | pass |
| 7 | jose-base64 | Encode a string with base64url | pass |
| 8 | dotenv | Parse an environment variable | pass |
| 9 | debug | Read a logger namespace | pass |
| 10 | yaml | Parse a numeric mapping | pass |
| 11 | kleur | Disable terminal coloring | pass |
| 12 | nanoid | Check the requested ID length | pass |
| 13 | mime-types | Look up a file extension | pass |
| 14 | fast-deep-equal | Compare nested arrays inside objects | pass |
| 15 | escape-html | Escape angle brackets | pass |
| 16 | bytes | Parse and format byte counts | pass |
| 17 | ms | Parse and format time intervals | pass |
| 18 | cookie | Parse cookies and serialize a value with a space | pass |
| 19 | lodash-array | Sum and chunk arrays using direct imports | pass |
| 20 | protobufjs | Parse a schema and round-trip primitive fields via Writer and Reader | pass |
| 21 | ajv | Compile a schema and validate a number with four profiled function bodies | pass with profile |
| 22 | axios-local | Execute request interceptor, local adapter and JSON response transformation | pass |
| 23 | express-local | Dispatch to a route handler with path parameters and a query string | pass |
| 24 | `methods_added_on_returned_subclasses` | Polymorphic returns, live getters and class replacement on a stack | pass |
| 25 | `dynamic_properties_and_iteration` | Inherited setters, destructuring, dynamic symbol keys and nullish for-in sources | pass |
| 26 | `querystring_parser_as_a_value` | Query parser aliases, repeated keys, percent decoding and a null prototype | pass |
| 27 | `callable_prototype_chain` | Callable prototype inheritance, cycle rejection and detachment | pass |
| 28 | `copied_event_descriptors_use_call_receiver` | Borrowed event listeners and descriptor receiver isolation | pass |
| 29 | `javascript_factory_preserves_callable_result` | Callable object identities across JS factories and aliases | pass |
| 30 | `array_join_and_optional_fields` | Optional properties, guarded arguments, URI coercion and array checks | pass |
| 31 | `constructor_and_prototype_aliases` | HTTP constructor identity, constants and prototype assignment | pass |
| 32 | `collection_iteration` | Live Map and Set iteration, Unicode, spread order and receivers | pass |
| 33 | `borrowed_builtins` | Extracted String, Array, ArrayBuffer and Map methods and size accessors | pass |
| 34 | `constructors_and_symbols` | Error construction, prototype aliases and class symbol storage | pass |
| 35 | `structured_stack` | Stack depth, function names, positive locations, lazy formatting and caching | pass |
| 36 | `date_mutation` | Date mutation, overflow, aliases, short years, truncation and invalid dates | pass |
| 37 | ajv without a profile | Reject unknown parameterized validator text | runtime-error (expected control) |
| 38 | ajv-values | Reuse the four functions for numeric and nonnumeric values with the same schema | pass with profile |
| 39 | `profiled_functions_match_node_and_refuse_unseen_sources` | Vary function arguments, test identity, remove the input profile and reject changed names or whitespace | pass |
| 40 | `malformed_function_profiles_preserve_existing_output` | Reject malformed rows, invalid bodies and reserved selector bindings | pass |
| 41 | `forwarded_method_argument_keeps_its_runtime_class` | Forward two classes through direct and indirect method calls to a constructor | pass |
| 42 | `function_constructor_calls_refuse_without_an_engine` | Preserve the no-engine boundary for unseen generated source | pass |
| 43 | `generated_constructors_require_an_exact_precompiled_body` | Keep the existing single-string constructor catalog working | pass |
