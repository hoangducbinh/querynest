\set ON_ERROR_STOP on
BEGIN;
CREATE SCHEMA customer_activity;
SET LOCAL search_path = customer_activity, pg_catalog;

CREATE TABLE customers (
    customer_id integer PRIMARY KEY,
    display_name text NOT NULL,
    email text NOT NULL UNIQUE
);
INSERT INTO customers
SELECT i, 'Customer ' || i, 'customer' || i || '@example.test'
FROM generate_series(1, 100000) AS s(i);

CREATE TABLE events (
    event_id bigint PRIMARY KEY,
    customer_id integer NOT NULL REFERENCES customers,
    occurred_at timestamptz NOT NULL,
    event_type text NOT NULL,
    details jsonb NOT NULL
) PARTITION BY RANGE (event_id);

DO $$
DECLARE
    p integer;
    first_id integer;
BEGIN
    FOR p IN 0..63 LOOP
        first_id := 1 + p * 50000;
        EXECUTE format(
            'CREATE TABLE %I PARTITION OF events FOR VALUES FROM (%s) TO (%s)',
            'events_' || lpad(p::text, 2, '0'), first_id, first_id + 50000
        );
        INSERT INTO events
        SELECT i, 1 + ((i::bigint * 7919) % 100000)::integer,
               timestamptz '2025-01-01 00:00:00+00' + i * interval '5 seconds',
               (ARRAY['view','search','cart','purchase'])[1 + ((i / 7) % 4)],
               jsonb_build_object('product_id', 1 + i % 17011, 'session', md5(i::text))
        FROM generate_series(first_id, first_id + 49999) AS s(i);
    END LOOP;
END $$;
CREATE INDEX ON events (customer_id, occurred_at);
ANALYZE customers;
ANALYZE events;
COMMIT;
