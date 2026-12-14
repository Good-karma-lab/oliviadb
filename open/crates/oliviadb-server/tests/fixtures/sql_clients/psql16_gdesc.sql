SELECT name AS "Column", pg_catalog.format_type(tp, tpm) AS "Type"
	FROM (VALUES ('a', '23'::pg_catalog.oid, -1),('b', '25'::pg_catalog.oid, -1)) s(name, tp, tpm)
