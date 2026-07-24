# SQL reserved-name case ledger

Upstream:

- `src/workerd/api/tests/sql-restrict-names-test.js`
- `src/workerd/api/tests/sql-restrict-names-test.wd-test`
- commit `191a27f941300dd8956f2afeb66c10a651108c0b`

- [x] mixed-case `_cf_` table names are rejected.
- [x] quoted `_cf_` names cannot bypass the restriction.
- [x] `_cf_` virtual tables are rejected case-insensitively.
- [x] ordinary FTS5 virtual tables can be created and dropped.
- [x] pre-existing reserved objects cannot be read, inserted, updated,
  deleted, altered, or dropped through the user SQL surface.
- [x] indexes, triggers, views, and tables are checked at SQLite's authorizer
  boundary rather than by parsing SQL text.

The authorizer runs while SQLite prepares a statement, not once per returned
row, so the restriction does not add work to cursor iteration.


