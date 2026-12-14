-- SPDX-License-Identifier: Apache-2.0
-- The bank-scale data set as the reference DL/I-to-JDBC adapter keeps it (bench/dli-jdbc/schema.sql):
-- one table per segment type, each row carrying its parents' keys, the primary key the hierarchic
-- path, keys compared bytewise (C collation). Foreign keys are added after the COPY (fk.sql) so the
-- load is timed with the parent checks DL/I's ISRT makes.
DROP TABLE IF EXISTS txnleg, txn, stmt, account, card, address, customer CASCADE;
CREATE TABLE customer (custno text COLLATE "C" PRIMARY KEY, data bytea NOT NULL);
CREATE TABLE address (custno text COLLATE "C" NOT NULL, addrno text COLLATE "C" NOT NULL, data bytea NOT NULL, PRIMARY KEY (custno, addrno));
CREATE TABLE card (custno text COLLATE "C" NOT NULL, cardno text COLLATE "C" NOT NULL, data bytea NOT NULL, PRIMARY KEY (custno, cardno));
CREATE TABLE account (custno text COLLATE "C" NOT NULL, acctno text COLLATE "C" NOT NULL, data bytea NOT NULL, PRIMARY KEY (custno, acctno));
CREATE TABLE stmt (custno text COLLATE "C" NOT NULL, acctno text COLLATE "C" NOT NULL, stmtno text COLLATE "C" NOT NULL, data bytea NOT NULL, PRIMARY KEY (custno, acctno, stmtno));
CREATE TABLE txn (custno text COLLATE "C" NOT NULL, acctno text COLLATE "C" NOT NULL, txnno text COLLATE "C" NOT NULL, data bytea NOT NULL, PRIMARY KEY (custno, acctno, txnno));
CREATE TABLE txnleg (custno text COLLATE "C" NOT NULL, acctno text COLLATE "C" NOT NULL, txnno text COLLATE "C" NOT NULL, legno text COLLATE "C" NOT NULL, data bytea NOT NULL, PRIMARY KEY (custno, acctno, txnno, legno));
