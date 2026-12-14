// SPDX-License-Identifier: Apache-2.0
// The BANK2 matrix harness (docs/benchmarks.md, "Bank-scale matrix"): the same Java program, the
// same calls, on OliviaDB's DL/I server and on a DL/I-to-JDBC adapter over PostgreSQL, on the
// seven-segment-type, four-level data set of bench/bank-scale/gen.py.
//   usage: Bank2 TARGET PHASE PROGRAMS WORKLOAD...     TARGET olivia-server | pg; PHASE cold | warm
// Every call's status, segment name and I/O area go into a CRC per workload and program; the
// two targets must print the same CRCs. Status codes follow the manuals as in DliJdbc.java:
// GE not found, GB end of database, GA when an unqualified GN or GNP reaches a higher level
// GK a different segment type at the same level (same table), (IBM IMS Messages and Codes, Volume 4, "DL/I status codes"; Application Programming APIs,
// "GN/GHN call"). Hierarchic sequence is the segment types in DBD order under each parent.
package bench;

import com.oliviadb.dli.DliProgram;
import com.oliviadb.dli.OliviaDbSystem;
import com.oliviadb.dli.Pcb;
import com.oliviadb.dli.Runtime;
import com.zaxxer.hikari.HikariConfig;
import com.zaxxer.hikari.HikariDataSource;
import java.lang.management.ManagementFactory;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.sql.Connection;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.SQLException;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.SplittableRandom;
import java.util.concurrent.CyclicBarrier;
import java.util.zip.CRC32;

public final class Bank2 {
    /** BENCH_DB=bank3: the deep-dossier data set (gen3.py: twelve segment types, 2,600 segments per root), else BANK2. */
    static final boolean B3 = "bank3".equals(System.getenv("BENCH_DB"));
    static final String ROOTSEG = B3 ? "ROOT3" : "CUSTOMER", ROOTFLD = B3 ? "ROOTKEY" : "CUSTNO", ROOTCOL = B3 ? "rootno" : "custno";
    static final String[] SEG = B3 ? new String[] {"", "ROOT3", "AA", "AAA", "AAAA", "AAB", "BB", "BBA", "BBAA", "BBB", "CC", "CCA", "CCB"}
        : new String[] {"", "CUSTOMER", "ADDRESS", "CARD", "ACCOUNT", "TXN", "TXNLEG", "STMT"};
    static final int NT = SEG.length - 1;
    static final String[] TAB = B3 ? new String[] {"", "root3", "aa", "aaa", "aaaa", "aab", "bb", "bba", "bbaa", "bbb", "cc", "cca", "ccb"}
        : new String[] {"", "customer", "address", "card", "account", "txn", "txnleg", "stmt"};
    static final int[] LEN = B3 ? new int[] {0, 100, 80, 60, 40, 60, 80, 60, 40, 60, 80, 50, 50} : new int[] {0, 200, 80, 60, 120, 80, 40, 60};
    static final int[] LEVEL = B3 ? new int[] {0, 1, 2, 3, 4, 3, 2, 3, 4, 3, 2, 3, 3} : new int[] {0, 1, 2, 2, 2, 3, 4, 3};
    // Sort key of each type: (custno, r1, k1, r2, k2, r3, k3), the tuple's order is hierarchic order.
    // Which key column fills k1, k2, k3, and the rank constants r1, r2, r3 of the type.
    // BANK3 (gen3.py): the rank of a type among its parent's child types, level by level, and the columns k1..k3 of the ancestors' keys.
    static final String[][] KEYCOLS = B3
        ? new String[][] {{}, {}, {"k1"}, {"k1", "k2"}, {"k1", "k2", "k3"}, {"k1", "k2"}, {"k1"}, {"k1", "k2"}, {"k1", "k2", "k3"}, {"k1", "k2"}, {"k1"}, {"k1", "k2"}, {"k1", "k2"}}
        : new String[][] {{}, {}, {"addrno"}, {"cardno"}, {"acctno"}, {"acctno", "txnno"}, {"acctno", "txnno", "legno"}, {"acctno", "stmtno"}};
    static final int[][] RANKS = B3
        ? new int[][] {{}, {0, 0, 0}, {1, 0, 0}, {1, 1, 0}, {1, 1, 1}, {1, 2, 0}, {2, 0, 0}, {2, 1, 0}, {2, 1, 1}, {2, 2, 0}, {3, 0, 0}, {3, 1, 0}, {3, 2, 0}}
        : new int[][] {{}, {0, 0, 0}, {1, 0, 0}, {2, 0, 0}, {3, 0, 0}, {3, 1, 0}, {3, 1, 1}, {3, 2, 0}};
    static final boolean GROUPS = !"0".equals(System.getenv("BENCH_CALL_GROUPS"));
    static final int SWEEP = Integer.getInteger("bench.sweep", 5000);

    static String cust(long i) { return String.format(B3 ? "D%09d" : "C%09d", i); }
    static String acct(long i, int j) { return String.format("A%08d%03d", i, j); }
    static String txn(int t) { return String.format("%06d", t); }
    static String ssa(String seg, String field, String value) { return String.format("%-8s(%-8s= %s)", seg, field, value); }

    interface Dli extends AutoCloseable {
        /** One call on database PCB number pcb (1 or 2): status code + segment name. */
        String call(int pcb, String func, byte[] io, String... ssas);
        default String call(String func, byte[] io, String... ssas) { return call(1, func, io, ssas); }
        void sync();
        /** REPL and the sync point of the held segment: one request when the binding has it. */
        String replaceSync(byte[] io);
        /** Two independent GUs on the two PCBs: one request when the binding has it. */
        String[] reads2(byte[] io1, String[] ssa1, byte[] io2, String[] ssa2);
        @Override void close();
    }

    static final class Olivia implements Dli {
        final OliviaDbSystem sys; final DliProgram prog; final Pcb[] pcb = new Pcb[3];
        Olivia(OliviaDbSystem s) { sys = s; prog = s.schedule(System.getenv().getOrDefault("BENCH_PSB", B3 ? "BANK3RD" : "BANK2RD"), Runtime.ASCII_LE); pcb[1] = prog.pcb(1); if (!B3) pcb[2] = prog.pcb(2); }
        public String call(int p, String func, byte[] io, String... ssas) {
            String st = ssas.length == 0 ? pcb[p].call(func, io).code() : pcb[p].call(func, io, ssas).code();
            return st + pcb[p].segmentName().trim();
        }
        public void sync() { prog.sync(); }
        public String replaceSync(byte[] io) {
            if (!GROUPS) { String st = call("REPL", io); sync(); return st; }
            int[] rc = new int[1], done = new int[1];
            byte[][] masks = {new byte[pcb[1].mask().length]};
            pcb[1].callGroupSync(new String[] {"REPL"}, new byte[][][] {{io}}, rc, masks, done);
            if (rc[0] == 0 && done[0] != 1) throw new IllegalStateException("blank but not committed");
            return status(rc[0]) + new String(masks[0], 20, 8, StandardCharsets.US_ASCII).trim();
        }
        static String status(int rc) {
            if (rc < 0) throw new IllegalStateException("return code " + rc);
            return rc == 0 ? "  " : "" + (char) (rc >> 8) + (char) (rc & 255);
        }
        public String[] reads2(byte[] io1, String[] s1, byte[] io2, String[] s2) {
            if (!GROUPS) return new String[] {call(1, "GU", io1, s1), call(2, "GU", io2, s2)};
            int[] rc = new int[2];
            byte[][][] args = {arg(io1, s1), arg(io2, s2)};
            int n = Pcb.callReads(new Pcb[] {pcb[1], pcb[2]}, new String[] {"GU", "GU"}, args, rc);
            if (n != 2) throw new IllegalStateException("callReads answered " + n);
            return new String[] {status(rc[0]) + pcb[1].segmentName().trim(), status(rc[1]) + pcb[2].segmentName().trim()};
        }
        static byte[][] arg(byte[] io, String[] ssas) {
            byte[][] a = new byte[ssas.length + 1][];
            a[0] = io;
            for (int i = 0; i < ssas.length; i++) a[i + 1] = ssas[i].getBytes(StandardCharsets.US_ASCII);
            return a;
        }
        public void close() { prog.close(); sys.close(); }
    }

    /** The reference DL/I-to-JDBC adapter: one table per segment type (bench/bank-scale/schema.sql); GU by key, GN and GNP as keyset reads of BATCH rows. */
    static final class Jdbc implements Dli {
        static final int BATCH = Integer.getInteger("bench.batch", 64);
        final Connection c;
        final PreparedStatement guC, guA, guAU, guT, gnAcct, gnAcctU, replA, gn, gnp;
        int lvl, ty; String[] pos = {"", "", "", "", ""}; // position: custno, then the type's key columns
        String parent;
        final ArrayDeque<Object[]> buf = new ArrayDeque<>();
        String bufKind; boolean bufEnd, tx;
        String[] held;

        static String branch(int t, boolean parented, boolean last) {
            String e = "''::text COLLATE \"C\"";
            String[] kc = KEYCOLS[t];
            String k1 = kc.length > 0 ? kc[0] : e, k2 = kc.length > 1 ? kc[1] : e, k3 = kc.length > 2 ? kc[2] : e;
            int[] r = RANKS[t];
            String tup = ROOTCOL + ", " + r[0] + ", " + k1 + ", " + r[1] + ", " + k2 + ", " + r[2] + ", " + k3;
            // The tuple is compared with the position (custno, r1, k1, r2, k2, r3, k3); a custno bound keeps the index scan short.
            String where = (parented ? ROOTCOL + " = ? AND " : ROOTCOL + " >= ? AND ") + "(" + tup + ") > (?, ?, ?, ?, ?, ?, ?)";
            String order = ROOTCOL + Arrays.stream(kc).map(x -> ", " + x).reduce("", String::concat);
            return "(SELECT " + t + " AS l, " + tup + ", data FROM " + TAB[t] + " WHERE " + where + " ORDER BY " + order + " LIMIT " + BATCH + ")";
        }
        static String union(boolean parented) {
            List<String> b = new ArrayList<>();
            for (int t = 1; t <= NT; t++) b.add(branch(t, parented, t == NT));
            return String.join(" UNION ALL ", b) + " ORDER BY 2, 3, 4, 5, 6, 7, 8 LIMIT " + BATCH;
        }

        Jdbc(HikariDataSource ds) {
            try {
                c = ds.getConnection();
                c.setAutoCommit(true);
                guC = c.prepareStatement("SELECT data FROM " + TAB[1] + " WHERE " + ROOTCOL + " = ?");
                guA = B3 ? null : c.prepareStatement("SELECT data FROM account WHERE custno = ? AND acctno = ?");
                guAU = B3 ? null : c.prepareStatement("SELECT data FROM account WHERE custno = ? AND acctno = ? FOR UPDATE");
                guT = B3 ? null : c.prepareStatement("SELECT data FROM txn WHERE custno = ? AND acctno = ? AND txnno = ?");
                gnAcct = B3 ? null : c.prepareStatement("SELECT custno, acctno, data FROM account WHERE (custno, acctno) > (?, ?) ORDER BY custno, acctno LIMIT ?");
                gnAcctU = B3 ? null : c.prepareStatement("SELECT custno, acctno, data FROM account WHERE (custno, acctno) > (?, ?) ORDER BY custno, acctno LIMIT ? FOR UPDATE");
                replA = B3 ? null : c.prepareStatement("UPDATE account SET data = ? WHERE custno = ? AND acctno = ?");
                gn = c.prepareStatement(union(false));
                gnp = c.prepareStatement(union(true));
            } catch (SQLException ex) { throw new IllegalStateException(ex); }
        }
        void begin() throws SQLException { if (!tx) { c.setAutoCommit(false); tx = true; } }
        static String val(String ssa) { return ssa.substring(ssa.indexOf("= ") + 2, ssa.length() - 1); }

        void bindGn(PreparedStatement p, boolean parented) throws SQLException {
            // Seven branches, each: bound on custno, then the seven position values (custno is the first of them).
            int i = 1;
            for (int t = 1; t <= NT; t++) {
                p.setString(i++, parented ? parent : pos[0]);
                String pc = ty == 0 ? (parented ? parent : pos[0]) : pos[0];
                p.setString(i++, pc);
                if (ty == 0) { p.setInt(i++, 0); p.setString(i++, ""); p.setInt(i++, 0); p.setString(i++, ""); p.setInt(i++, 0); p.setString(i++, ""); continue; }
                int[] r = RANKS[ty]; String[] kc = KEYCOLS[ty];
                p.setInt(i++, r[0]); p.setString(i++, kc.length > 0 ? pos[1] : "");
                p.setInt(i++, r[1]); p.setString(i++, kc.length > 1 ? pos[2] : "");
                p.setInt(i++, r[2]); p.setString(i++, kc.length > 2 ? pos[3] : "");
            }
        }

        String set(int t, Object[] row, byte[] io, boolean gnCall) {
            String st = "  ";
            if (gnCall && lvl > 0 && LEVEL[t] < lvl) st = "GA";
            else if (gnCall && lvl > 0 && LEVEL[t] == lvl && t != ty) st = "GK";
            lvl = LEVEL[t]; ty = t;
            pos[0] = (String) row[1];
            String[] kc = KEYCOLS[t];
            pos[1] = kc.length > 0 ? (String) row[3] : ""; pos[2] = kc.length > 1 ? (String) row[5] : ""; pos[3] = kc.length > 2 ? (String) row[7] : "";
            byte[] data = (byte[]) row[8];
            System.arraycopy(data, 0, io, 0, data.length);
            return st + SEG[t];
        }
        String setKeys(int t, String cc, String a, String x, byte[] data, byte[] io) {
            lvl = LEVEL[t]; ty = t; pos[0] = cc; pos[1] = a; pos[2] = x; pos[3] = "";
            System.arraycopy(data, 0, io, 0, data.length);
            return "  " + SEG[t];
        }

        public String call(int pcbNo, String func, byte[] io, String... ssas) {
            try {
                switch (func) {
                    case "GU": case "GHU": {
                        buf.clear(); bufKind = null;
                        boolean hold = func.equals("GHU");
                        PreparedStatement p; int t;
                        if (ssas.length == 1) { p = guC; p.setString(1, val(ssas[0])); t = 1; }
                        else if (ssas.length == 2) {
                            if (hold) begin();
                            p = hold ? guAU : guA; p.setString(1, val(ssas[0])); p.setString(2, val(ssas[1])); t = 4;
                        } else { p = guT; p.setString(1, val(ssas[0])); p.setString(2, val(ssas[1])); p.setString(3, val(ssas[2])); t = 5; }
                        try (ResultSet r = p.executeQuery()) {
                            if (!r.next()) return "GE" + SEG[ty];
                            parent = val(ssas[0]);
                            if (hold) held = new String[] {val(ssas[0]), val(ssas[1])};
                            return setKeys(t, val(ssas[0]), ssas.length > 1 ? val(ssas[1]) : "", ssas.length > 2 ? val(ssas[2]) : "", r.getBytes(1), io);
                        }
                    }
                    case "GN": case "GHN": {
                        if (ssas.length == 1) return gnAccount(io, func.equals("GHN"));
                        return next("GN", gn, false, io, "GB");
                    }
                    case "GNP": return next("GNP", gnp, true, io, "GE");
                    case "REPL": {
                        begin();
                        replA.setBytes(1, Arrays.copyOf(io, 120)); replA.setString(2, held[0]); replA.setString(3, held[1]);
                        replA.executeUpdate();
                        held = null;
                        return "  " + SEG[ty];
                    }
                    default: throw new IllegalArgumentException("the adapter has no " + func);
                }
            } catch (SQLException ex) { throw new IllegalStateException(ex); }
        }

        String next(String kind, PreparedStatement p, boolean parented, byte[] io, String end) throws SQLException {
            if (!kind.equals(bufKind)) { buf.clear(); bufEnd = false; bufKind = kind; }
            if (buf.isEmpty() && !bufEnd) {
                bindGn(p, parented);
                try (ResultSet r = p.executeQuery()) {
                    int n = 0;
                    while (r.next()) {
                        buf.add(new Object[] {r.getInt(1), r.getString(2), r.getInt(3), r.getString(4), r.getInt(5), r.getString(6), r.getInt(7), r.getString(8), r.getBytes(9)});
                        n++;
                    }
                    bufEnd = n < BATCH;
                }
            }
            Object[] row = buf.poll();
            if (row == null) return end + SEG[ty];
            return set((Integer) row[0], row, io, true);
        }

        String gnAccount(byte[] io, boolean hold) throws SQLException {
            String kind = hold ? "GHNACCOUNT" : "GNACCOUNT";
            if (!kind.equals(bufKind)) { buf.clear(); bufEnd = false; bufKind = kind; }
            if (buf.isEmpty() && !bufEnd) {
                if (hold) begin();
                PreparedStatement p = hold ? gnAcctU : gnAcct;
                p.setString(1, pos[0]); p.setString(2, ty >= 4 ? pos[1] : ""); p.setInt(3, BATCH);
                try (ResultSet r = p.executeQuery()) {
                    int n = 0;
                    while (r.next()) { buf.add(new Object[] {4, r.getString(1), r.getString(2), r.getBytes(3)}); n++; }
                    bufEnd = n < BATCH;
                }
            }
            Object[] row = buf.poll();
            if (row == null) return "GB" + SEG[ty];
            if (hold) held = new String[] {(String) row[1], (String) row[2]};
            return setKeys(4, (String) row[1], (String) row[2], "", (byte[]) row[3], io);
        }

        public void sync() {
            try {
                if (tx) { c.commit(); c.setAutoCommit(true); tx = false; }
                buf.clear(); bufKind = null;
            } catch (SQLException ex) { throw new IllegalStateException(ex); }
        }
        public String replaceSync(byte[] io) { String st = call("REPL", io); sync(); return st; }
        public String[] reads2(byte[] io1, String[] s1, byte[] io2, String[] s2) {
            return new String[] {call(1, "GU", io1, s1), call(2, "GU", io2, s2)};
        }
        public void close() { try { sync(); c.close(); } catch (SQLException ex) { throw new IllegalStateException(ex); } }
    }

    // ---- workloads ----

    static final class Ctx {
        final long customers; final int prog, progs; final SplittableRandom rng; final CRC32 crc = new CRC32(); long calls;
        Ctx(long customers, int prog, int progs, long seed) { this.customers = customers; this.prog = prog; this.progs = progs; rng = new SplittableRandom(seed); }
        long customer() { return prog + (long) progs * rng.nextLong(customers / progs); }
        String rec(String st, byte[] io) {
            calls++;
            boolean got = st.startsWith("  ") || st.startsWith("GA") || st.startsWith("GK");
            crc.update((got ? st : st.substring(0, 2)).getBytes(StandardCharsets.US_ASCII));
            if (got) crc.update(io, 0, LEN[Arrays.asList(SEG).indexOf(st.substring(2))]);
            return st.substring(0, 2);
        }
    }
    interface Op { void run(Dli d, Ctx c); }

    /** A random customer, one of its first accounts or one of its first transactions (every customer has account 0 and 4 or more transactions). */
    static void gu(Dli d, Ctx c) {
        byte[] io = new byte[200];
        long i = c.customer();
        int k = c.rng.nextInt(10);
        if (B3) { c.rec(d.call("GU", io, ssa(ROOTSEG, ROOTFLD, cust(i))), io); return; }
        String[] s = k < 4 ? new String[] {ssa("CUSTOMER", "CUSTNO", cust(i))}
            : k < 7 ? new String[] {ssa("CUSTOMER", "CUSTNO", cust(i)), ssa("ACCOUNT", "ACCTNO", acct(i, 0))}
            : new String[] {ssa("CUSTOMER", "CUSTNO", cust(i)), ssa("ACCOUNT", "ACCTNO", acct(i, 0)), ssa("TXN", "TXNNO", txn(c.rng.nextInt(4)))};
        c.rec(d.call("GU", io, s), io);
    }
    /** A customer and its dependents by type (the pattern workload): GU, then GNPs of ADDRESS, CARD and ACCOUNT, each until it fails. */
    static void typed(Dli d, Ctx c) {
        byte[] io = new byte[200];
        c.rec(d.call("GU", io, ssa(ROOTSEG, ROOTFLD, cust(c.customer()))), io);
        for (String t : new String[] {"ADDRESS", "CARD", "ACCOUNT"}) {
            String st;
            do { st = c.rec(d.call("GNP", io, String.format("%-8s ", t)), io); } while (st.equals("  "));
        }
    }
    static void dossier(Dli d, Ctx c) {
        byte[] io = new byte[200];
        c.rec(d.call("GU", io, ssa(ROOTSEG, ROOTFLD, cust(c.customer()))), io);
        String st;
        do { st = c.rec(d.call("GNP", io), io); } while (st.equals("  ") || st.equals("GA") || st.equals("GK"));
    }
    /** A GU of a root that does not exist: the call's whole path (client, wire, dispatch, lookup) without a segment to return. */
    static void ge(Dli d, Ctx c) {
        byte[] io = new byte[200];
        String st = c.rec(d.call("GU", io, ssa(ROOTSEG, ROOTFLD, cust(c.customers + 1 + c.rng.nextInt(1000)))), io);
        if (!st.equals("GE")) throw new IllegalStateException("status " + st);
    }
    static void update(Dli d, Ctx c) {
        byte[] io = new byte[200];
        long i = c.customer();
        c.rec(d.call("GHU", io, ssa("CUSTOMER", "CUSTNO", cust(i)), ssa("ACCOUNT", "ACCTNO", acct(i, 0))), io);
        bump(io);
        check(c.rec(d.replaceSync(io), io));
    }
    static void bump(byte[] io) {
        long bal = Long.parseLong(new String(io, 12, 15, StandardCharsets.US_ASCII)) + 1;
        System.arraycopy(String.format("%015d", bal).getBytes(StandardCharsets.US_ASCII), 0, io, 12, 15);
    }
    static void mix(Dli d, Ctx c) {
        int r = c.rng.nextInt(100);
        if (r < 60) gu(d, c); else if (r < 80) dossier(d, c); else update(d, c);
    }
    /** Two independent reads: a customer through PCB 1 and one of its transactions through PCB 2. */
    static void reads2(Dli d, Ctx c) {
        byte[] a = new byte[200], b = new byte[200];
        long i = c.customer(), j = c.customer();
        String[] st = d.reads2(a, new String[] {ssa("CUSTOMER", "CUSTNO", cust(i))}, b,
            new String[] {ssa("CUSTOMER", "CUSTNO", cust(j)), ssa("ACCOUNT", "ACCTNO", acct(j, 0)), ssa("TXN", "TXNNO", txn(c.rng.nextInt(4)))});
        c.rec(st[0], a); c.rec(st[1], b);
    }
    static void reads2seq(Dli d, Ctx c) {
        byte[] a = new byte[200], b = new byte[200];
        long i = c.customer(), j = c.customer();
        c.rec(d.call(1, "GU", a, ssa("CUSTOMER", "CUSTNO", cust(i))), a);
        c.rec(d.call(2, "GU", b, ssa("CUSTOMER", "CUSTNO", cust(j)), ssa("ACCOUNT", "ACCTNO", acct(j, 0)), ssa("TXN", "TXNNO", txn(c.rng.nextInt(4)))), b);
    }
    static void check(String st) { if (!st.equals("  ")) throw new IllegalStateException("status " + st); }

    /** A sweep: GU of a customer, then SWEEP GN calls through the hierarchy (the program's share of the database). */
    static long sweep(Dli d, Ctx c, List<Long> t) {
        long lo = c.customers * c.prog / c.progs;
        byte[] io = new byte[200];
        long t0 = System.nanoTime();
        c.rec(d.call("GU", io, ssa("CUSTOMER", "CUSTNO", cust(lo))), io);
        t.add(System.nanoTime() - t0);
        // A large sweep (bench.sweep over 100,000 calls) keeps one sample per 1,000 calls (their mean), not one per call.
        boolean big = SWEEP > 100_000;
        long chunk = System.nanoTime();
        for (int n = 0; n < SWEEP; n++) {
            t0 = System.nanoTime();
            String st = d.call("GN", io);
            if (!big) t.add(System.nanoTime() - t0);
            else if (n % 1000 == 999) { long now = System.nanoTime(); t.add((now - chunk) / 1000); chunk = now; }
            if (c.rec(st, io).equals("GB")) break;
        }
        return 0;
    }
    /** One program: GHN through SWEEP accounts from its share, REPL each, a sync point every 100 (REPL and sync point in one request when the binding has it). */
    static void batchUpdate(Dli d, Ctx c, List<Long> t) {
        long lo = c.customers * c.prog / c.progs;
        byte[] io = new byte[200];
        c.rec(d.call("GU", io, ssa("CUSTOMER", "CUSTNO", cust(lo))), io);
        for (int n = 1; n <= SWEEP / 4; n++) {
            long t0 = System.nanoTime();
            String st = c.rec(d.call("GHN", io, "ACCOUNT  "), io);
            if (st.equals("GB")) break;
            check(st);
            bump(io);
            if (n % 100 == 0) {
                String key = new String(io, 0, 12, StandardCharsets.US_ASCII);
                check(c.rec(d.replaceSync(io), io));
                long cn = Long.parseLong(key.substring(1, 9));
                c.rec(d.call("GU", io, ssa("CUSTOMER", "CUSTNO", cust(cn)), ssa("ACCOUNT", "ACCTNO", key)), io);
            } else {
                check(c.rec(d.call("REPL", io), io));
            }
            t.add(System.nanoTime() - t0);
        }
        d.sync();
    }

    record Workload(String name, Op op, long ops) {}

    // ---- server probes: CPU and block reads of the database container's cgroup ----

    static final class Probe {
        final String container;
        long cpuUs = -1, rbytes = -1, rios = -1, pgRead = -1, pgHit = -1, outSegs = -1, inSegs = -1, retrans = -1, delAcks = -1;
        /** The server's own counters (`dli_server` of GET /v1/admin/stats), when BENCH_ADMIN_KEY and BENCH_STATS_URL are set. */
        java.util.Map<String, Long> srv = null;
        Probe(String c) { container = c; }
        static java.util.Map<String, Long> srvCounters() {
            String key = System.getenv("BENCH_ADMIN_KEY"), url = System.getenv("BENCH_STATS_URL");
            if (key == null || key.isEmpty() || url == null || url.isEmpty()) return null;
            System.setProperty("jdk.internal.httpclient.disableHostnameVerification", "true");
            try {
                javax.net.ssl.SSLContext sc = javax.net.ssl.SSLContext.getInstance("TLS");
                sc.init(null, new javax.net.ssl.TrustManager[] {new javax.net.ssl.X509TrustManager() {
                    public void checkClientTrusted(java.security.cert.X509Certificate[] c, String a) {}
                    public void checkServerTrusted(java.security.cert.X509Certificate[] c, String a) {}
                    public java.security.cert.X509Certificate[] getAcceptedIssuers() { return new java.security.cert.X509Certificate[0]; }
                }}, null);
                javax.net.ssl.SSLParameters ssl = new javax.net.ssl.SSLParameters();
                ssl.setEndpointIdentificationAlgorithm("");
                java.net.http.HttpClient hc = java.net.http.HttpClient.newBuilder().sslContext(sc).sslParameters(ssl).build();
                String body = hc.send(java.net.http.HttpRequest.newBuilder(java.net.URI.create(url)).header("Authorization", "Bearer " + key).build(),
                    java.net.http.HttpResponse.BodyHandlers.ofString()).body();
                java.util.regex.Matcher m = java.util.regex.Pattern.compile("\"dli_server\"\\s*:\\s*\\{([^}]*)\\}").matcher(body);
                if (!m.find()) return null;
                java.util.Map<String, Long> out = new java.util.LinkedHashMap<>();
                java.util.regex.Matcher kv = java.util.regex.Pattern.compile("\"(\\w+)\"\\s*:\\s*(\\d+)").matcher(m.group(1));
                while (kv.find()) out.put(kv.group(1), Long.parseLong(kv.group(2)));
                return out;
            } catch (Exception e) { System.err.println("Exception: srv counters: " + e); return null; }
        }
        static String sh(String... cmd) {
            try {
                Process p = new ProcessBuilder(cmd).redirectErrorStream(true).start();
                String s = new String(p.getInputStream().readAllBytes());
                p.waitFor();
                return s;
            } catch (Exception e) { return ""; }
        }
        long tcp(String file, String prefix, String field) {
            String[] l = sh("docker", "exec", container, "cat", file).split("\n");
            for (int i = 0; i + 1 < l.length; i++)
                if (l[i].startsWith(prefix) && l[i + 1].startsWith(prefix)) {
                    String[] h = l[i].split(" "), v = l[i + 1].split(" ");
                    for (int j = 0; j < h.length && j < v.length; j++) if (h[j].equals(field)) return Long.parseLong(v[j]);
                }
            return -1;
        }
        Probe read() {
            Probe r = new Probe(container);
            if (container == null) return r;
            r.srv = srvCounters();
            String cpu = sh("docker", "exec", container, "cat", "/sys/fs/cgroup/cpu.stat");
            for (String l : cpu.split("\n")) if (l.startsWith("usage_usec ")) r.cpuUs = Long.parseLong(l.substring(11).trim());
            long rb = 0, ri = 0;
            for (String l : sh("docker", "exec", container, "cat", "/sys/fs/cgroup/io.stat").split("\n"))
                for (String w : l.split(" ")) {
                    if (w.startsWith("rbytes=")) rb += Long.parseLong(w.substring(7));
                    if (w.startsWith("rios=")) ri += Long.parseLong(w.substring(5));
                }
            r.rbytes = rb; r.rios = ri;
            // The server's TCP counters (its own network namespace): segments per call, retransmissions, delayed ACKs.
            r.outSegs = tcp("/proc/net/snmp", "Tcp:", "OutSegs"); r.inSegs = tcp("/proc/net/snmp", "Tcp:", "InSegs");
            r.retrans = tcp("/proc/net/snmp", "Tcp:", "RetransSegs"); r.delAcks = tcp("/proc/net/netstat", "TcpExt:", "DelayedACKs");
            if (container.contains("-pg")) {
                String o = sh("docker", "exec", container, "psql", "-U", "bench", "bench", "-Atc", "select sum(blks_read), sum(blks_hit) from pg_stat_database where datname='bench'").trim();
                String[] f = o.split("\\|");
                if (f.length == 2) { r.pgRead = Long.parseLong(f[0]); r.pgHit = Long.parseLong(f[1]); }
            }
            return r;
        }
    }

    static long calls0(Ctx[] c) { long n = 0; for (Ctx x : c) n += x.calls; return n; }
    static long processCpuNanos() { return ((com.sun.management.OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean()).getProcessCpuTime(); }
    static String load() { return Probe.sh("sh", "-c", "uptime | sed 's/.*load averages*: //'").trim(); }

    interface Factory { Dli open(); }

    static void run(String target, String phase, String container, Factory f, long customers, int progs, Workload w) throws Exception {
        CyclicBarrier ready = new CyclicBarrier(progs + 1), go = new CyclicBarrier(progs + 1), end = new CyclicBarrier(progs + 1);
        long[][] lat = new long[progs][];
        Ctx[] ctx = new Ctx[progs];
        Throwable[] err = new Throwable[1];
        Thread[] th = new Thread[progs];
        boolean warm = phase.equals("warm");
        for (int p = 0; p < progs; p++) {
            final int pp = p;
            th[p] = new Thread(() -> {
                try (Dli d = f.open()) {
                    long seed = 1000L * w.name.hashCode() + pp;
                    Ctx c = new Ctx(customers, pp, progs, seed);
                    boolean special = w.name.equals("gn-sweep") || w.name.equals("batch-update");
                    long per = special ? 0 : Math.max(1, w.ops / progs);
                    if (warm) { // the untimed pass: the same operations once
                        Ctx wc = new Ctx(customers, pp, progs, seed);
                        List<Long> sink = new ArrayList<>();
                        pass(w, d, wc, per, sink);
                    }
                    c = new Ctx(customers, pp, progs, seed);
                    ctx[pp] = c;
                    List<Long> t = new ArrayList<>();
                    ready.await();
                    go.await();
                    pass(w, d, c, per, t);
                    d.sync();
                    lat[pp] = t.stream().mapToLong(Long::longValue).toArray();
                    end.await();
                } catch (Throwable e) {
                    err[0] = e; ready.reset(); go.reset(); end.reset();
                }
            });
            th[p].start();
        }
        ready.await();
        Probe pr = new Probe(container);
        Probe a = pr.read();
        String load0 = load();
        long cpu0 = processCpuNanos(), t0 = System.nanoTime();
        go.await();
        end.await();
        long wall = System.nanoTime() - t0, cpu1 = processCpuNanos();
        Probe b = pr.read();
        String load1 = load();
        for (Thread t : th) t.join();
        if (err[0] != null) throw new RuntimeException(target + " " + w.name, err[0]);
        long ops = 0, calls = 0;
        List<Long> all = new ArrayList<>();
        StringBuilder crc = new StringBuilder();
        for (int p = 0; p < progs; p++) {
            ops += lat[p].length; calls += ctx[p].calls;
            for (long x : lat[p]) all.add(x);
            crc.append(p == 0 ? "" : ",").append(Long.toHexString(ctx[p].crc.getValue()));
        }
        long[] s = all.stream().mapToLong(Long::longValue).sorted().toArray();
        double[] q = new double[3]; double[] pq = {0.5, 0.99, 0.999};
        for (int i = 0; i < 3; i++) q[i] = s.length == 0 ? 0 : s[(int) Math.min(s.length - 1, (long) (s.length * pq[i]))] / 1000.0;
        double secs = wall / 1e9;
        java.util.function.BiFunction<Long, Long, String> per = (x, y) -> x < 0 || y < 0 ? "null" : String.format(Locale.ROOT, "%.3f", (y - x) / (double) Math.max(1, calls0(ctx)));
        String srvCpu = a.cpuUs < 0 ? "null" : String.format(Locale.ROOT, "%.1f", (b.cpuUs - a.cpuUs) / (double) ops);
        String rb = a.rbytes < 0 ? "null" : String.format(Locale.ROOT, "%.0f", (b.rbytes - a.rbytes) / (double) ops);
        String ri = a.rios < 0 ? "null" : String.format(Locale.ROOT, "%.3f", (b.rios - a.rios) / (double) ops);
        String pgr = a.pgRead < 0 ? "null" : String.format(Locale.ROOT, "%.3f", (b.pgRead - a.pgRead) / (double) ops);
        StringBuilder srvd = new StringBuilder("{");
        if (a.srv != null && b.srv != null) {
            for (java.util.Map.Entry<String, Long> e : b.srv.entrySet()) {
                if (srvd.length() > 1) srvd.append(',');
                srvd.append('"').append(e.getKey()).append("\":").append(e.getValue() - a.srv.getOrDefault(e.getKey(), 0L));
            }
        }
        srvd.append('}');
        String pgh = a.pgHit < 0 ? "null" : String.format(Locale.ROOT, "%.3f", (b.pgHit - a.pgHit) / (double) ops);
        System.out.printf(Locale.ROOT,
            "{\"target\":\"%s\",\"phase\":\"%s\",\"rtt_ms\":\"%s\",\"workload\":\"%s\",\"programs\":%d,\"ops\":%d,\"calls\":%d,\"secs\":%.3f,\"ops_per_s\":%.1f,"
            + "\"p50_us\":%.1f,\"p99_us\":%.1f,\"p999_us\":%.1f,\"server_cpu_us_per_op\":%s,\"client_cpu_us_per_op\":%.1f,"
            + "\"tcp_out_segs_per_call\":%s,\"tcp_in_segs_per_call\":%s,\"tcp_retrans\":%s,\"delayed_acks_per_call\":%s,\"calls_per_op\":%.2f,"
            + "\"srv_delta\":%s,\"read_bytes_per_op\":%s,\"read_ios_per_op\":%s,\"pg_blks_read_per_op\":%s,\"pg_blks_hit_per_op\":%s,\"load_before\":\"%s\",\"load_after\":\"%s\",\"crc\":\"%s\"}%n",
            target, phase, System.getenv().getOrDefault("BENCH_RTT_MS", "0"), w.name, progs, ops, calls, secs, ops / secs, q[0], q[1], q[2], srvCpu, (cpu1 - cpu0) / 1e3 / ops,
            per.apply(a.outSegs, b.outSegs), per.apply(a.inSegs, b.inSegs), a.retrans < 0 ? "null" : "" + (b.retrans - a.retrans), per.apply(a.delAcks, b.delAcks), calls / (double) Math.max(1, ops),
            srvd, rb, ri, pgr, pgh, load0, load1, crc);
        System.out.flush();
    }

    static void pass(Workload w, Dli d, Ctx c, long per, List<Long> t) {
        if (w.name.equals("gn-sweep")) { sweep(d, c, t); return; }
        if (w.name.equals("batch-update")) { batchUpdate(d, c, t); return; }
        for (long n = 0; n < per; n++) {
            long t0 = System.nanoTime();
            w.op.run(d, c);
            t.add(System.nanoTime() - t0);
        }
    }

    public static void main(String[] a) throws Exception {
        String target = a[0], phase = a[1];
        int progs = Integer.parseInt(a[2]);
        long customers = Long.parseLong(System.getenv().getOrDefault("BENCH_CUSTOMERS", B3 ? "3800" : "116900"));
        long scale = Long.parseLong(System.getenv().getOrDefault("BENCH_OPS", "8000"));
        Workload[] ws = {
            new Workload("gu", Bank2::gu, 2 * scale),
            new Workload("gn-sweep", null, 0),
            new Workload("gnp-dossier", Bank2::dossier, scale / 8),
            new Workload("typed-dossier", Bank2::typed, scale / 8),
            new Workload("online-mix", Bank2::mix, scale),
            new Workload("batch-update", null, 0),
            new Workload("reads2", Bank2::reads2, scale),
            new Workload("reads2-seq", Bank2::reads2seq, scale),
            new Workload("ge", Bank2::ge, 2 * scale),
            new Workload("deep-dossier", Bank2::dossier, Long.parseLong(System.getenv().getOrDefault("BENCH_DEEP_OPS", "16"))),
        };
        List<String> want = Arrays.asList(a).subList(3, a.length);
        Factory f; String container; AutoCloseable owner = () -> {};
        if (target.equals("pg")) {
            HikariConfig hc = new HikariConfig();
            hc.setJdbcUrl(System.getenv().getOrDefault("BENCH_PG_URL", "jdbc:postgresql://127.0.0.1:55434/bench?sslmode=require&user=bench&password=bench"));
            hc.setMaximumPoolSize(progs);
            HikariDataSource ds = new HikariDataSource(hc);
            f = () -> new Jdbc(ds); container = "oliviadb-bank2-pg"; owner = ds;
        } else {
            Path lib = Path.of(System.getenv().getOrDefault("BENCH_LIB", "lib"));
            f = () -> {
                OliviaDbSystem s = OliviaDbSystem.open(Path.of(System.getenv().getOrDefault("BENCH_STORE", "store")));
                s.loadLibrary(lib);
                return new Olivia(s);
            };
            container = "oliviadb-bank2-db";
        }
        for (Workload w : ws) {
            if (!want.isEmpty() && !want.contains(w.name)) continue;
            if (w.name.equals("batch-update") && progs != 1) continue;
            run(target, phase, container, f, customers, progs, w);
        }
        owner.close();
    }
}
