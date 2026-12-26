Keep README.md concise and focused on usage. Open with a paragraph describing
the crate and its two macros. Give records and enums separate sections, each
with a simple working example and a clearly labeled generated API. Show the
actual method signatures, including constructor bounds and return types.
Introduce generated types before using them in examples. Explain ownership
and conversions briefly in prose. Describe what the API does in declarative
sentences. Reserve imperatives for steps in a procedure.

In Advanced usage, give each feature a short subsection with a code example
showing where its options go and how to use the resulting API. State prerequisites
and safety requirements before the example. Avoid shared macro option tables,
enum conversion tables, implementation details, and development history.

README.md doubles as crate documentation. Keep working examples runnable as
doctests, mark signature-only blocks as `rust,ignore`, and check changes with
`cargo test --doc -p datarc`.
