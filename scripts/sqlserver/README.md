# SQL Server performance fixtures

Target: the disposable restored database `AdventureWorksLT2019_Test` in the local
`mssql-test` Docker container. The seed adds only the `StressTest` schema and its
own tables. Existing `SalesLT` data is unchanged. Do not run this against a company
or production database.

Expected contents:

- `StressTest.Customers`: 100,000 synthetic customers.
- `StressTest.BigOrders`: 1,000,000 rows, 20 columns, primary key and an index on
  `(CustomerID, OrderDate)` including status and amount.
- `StressTest.WideRows`: 20,000 rows, 121 columns, including nullable Unicode text,
  dates and decimals.
- `StressTest.Catalog_0001` through `Catalog_3000`: 3 rows and 25 columns each,
  with primary and foreign keys. Together these exercise a large catalog without
  generating billions of rows.

This fixture stresses catalog loading, completion, the sidebar, relationships,
wide grids and result rendering. It does not simulate network latency or place a
million rows in every catalog table. The data volume is intentionally bounded;
actual disk/log usage depends on the SQL Server configuration.

Run from the repository root (requires the container's original
`MSSQL_SA_PASSWORD` environment variable to still match the current password):

```sh
docker cp scripts/sqlserver/stress-seed.sql mssql-test:/tmp/dbplayground-stress-seed.sql
docker exec mssql-test bash -lc 'SQLCMDPASSWORD="$MSSQL_SA_PASSWORD" /opt/mssql-tools18/bin/sqlcmd -S localhost -U sa -C -b -i /tmp/dbplayground-stress-seed.sql'
```

The seed does not drop, truncate or delete existing data. It skips existing
catalog tables and fills missing order ID ranges, so a completed run can be
repeated. A session application lock prevents overlapping runs of this script.

In the desktop app, select `AdventureWorksLT2019_Test` and explicitly refresh the
schema once after seeding. Search for `StressTest.BigOrders` or
`StressTest.WideRows`. Query examples are in `stress-queries.sql`. Indexed reads
help distinguish client/network overhead from deliberately heavier aggregate
queries. `SET STATISTICS IO/TIME` output is visible in sqlcmd/SSMS; the app may
show only the row result sets.

## Native performance checks

The ignored native test `mssql::tests::live_sqlserver_stress_performance` measures
connection plus catalog loading, catalog JSON serialization, three indexed
3-row reads, and three 100-row/121-column reads, and three batches containing a 1,000-row/121-column
set plus a 1,000-row BigOrders set. Run it with the existing
`SQLSERVER_TEST_*` environment variables and Cargo's test runner (`--ignored
--nocapture`). This compiles/runs tests only, not a release application bundle.
It performs reads against `AdventureWorksLT2019_Test` and reports `STRESS_PERF`
JSON without credentials. Debug native timings should not be treated as release
performance or a reproduction of hotspot network conditions.


The native `live_sqlserver_driver` integration test checks that cancellation interrupts WAITFOR within two seconds, preserves the session and temporary tables, and removes the request from the server DMV. The fixture login needs DMV visibility. Desktop QA can also stop a long SELECT, confirm subsequent batches are skipped, and run a fresh query on the same connection.
